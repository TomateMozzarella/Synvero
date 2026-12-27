use std::sync::{Arc, OnceLock};
use std::time::Duration;

use lettre::message::header::ContentType;
use lettre::transport::smtp::authentication::Credentials;
use lettre::{Message, SmtpTransport, Transport};
use serde_json::json;
use synvero_core::{AppPreferences, EmailConfig, GotifyConfig, WebhookConfig, WebhookFormat};

use crate::notify_ntfy::send_ntfy_async;

pub const SECRET_GOTIFY_TOKEN: &str = "gotify_token";
pub const SECRET_SMTP_PASSWORD: &str = "smtp_password";

pub type DesktopToastHandler = Arc<dyn Fn(&str, &str, bool) + Send + Sync>;
static DESKTOP_TOAST_HANDLER: OnceLock<DesktopToastHandler> = OnceLock::new();

/// Registers a native desktop notification callback (used by `synvero-daemon` to show
/// native Windows 11 tray/Action Center notifications when the UI is closed).
pub fn set_desktop_toast_handler(handler: DesktopToastHandler) {
    let _ = DESKTOP_TOAST_HANDLER.set(handler);
}

#[derive(Debug, Clone, Copy)]
pub enum NotificationEventKind {
    Error,
    TargetOffline,
    TargetReconnected,
    Conflict,
    SafetyBlocked,
    SyncCompleted,
    UpdateAvailable,
}

impl NotificationEventKind {
    pub fn is_error(self) -> bool {
        matches!(
            self,
            Self::Error | Self::TargetOffline | Self::Conflict | Self::SafetyBlocked
        )
    }

    pub fn is_enabled(self, prefs: &AppPreferences) -> bool {
        let ev = &prefs.notification_events;
        match self {
            Self::Error => ev.on_error,
            Self::TargetOffline => ev.on_target_offline,
            Self::TargetReconnected => ev.on_target_reconnected,
            Self::Conflict => ev.on_conflict,
            Self::SafetyBlocked => ev.on_safety_blocked,
            Self::SyncCompleted => ev.on_sync_completed,
            Self::UpdateAvailable => ev.on_update_available,
        }
    }
}

/// Dispatches a notification asynchronously to the native desktop toast handler (if registered)
/// and all enabled external providers (ntfy, Gotify, Webhook, Email) when the event type is enabled.
pub fn dispatch_notification(
    prefs: &AppPreferences,
    event: NotificationEventKind,
    title: &str,
    message: &str,
) {
    if !event.is_enabled(prefs) {
        return;
    }

    let is_error = event.is_error();

    // 0. Native desktop notification (daemon tray toast on Windows 11)
    if prefs.desktop_toasts {
        if let Some(handler) = DESKTOP_TOAST_HANDLER.get() {
            handler(title, message, is_error);
        }
    }

    // 1. ntfy
    if prefs.ntfy.enabled {
        let mut ntfy_cfg = prefs.ntfy.clone();
        ntfy_cfg.notify_on_error = true;
        ntfy_cfg.notify_on_success = true;
        send_ntfy_async(&ntfy_cfg, title, message, is_error);
    }

    // 2. Gotify
    if prefs.gotify.enabled {
        let cfg = prefs.gotify.clone();
        let t = title.to_string();
        let m = message.to_string();
        std::thread::spawn(move || {
            if let Err(err) = send_gotify(&cfg, &t, &m) {
                tracing::warn!(error = %err, "Gotify notification failed");
            }
        });
    }

    // 3. Webhook (Generic JSON / Discord / Slack)
    if prefs.webhook.enabled {
        let cfg = prefs.webhook.clone();
        let t = title.to_string();
        let m = message.to_string();
        std::thread::spawn(move || {
            if let Err(err) = send_webhook(&cfg, &t, &m, is_error) {
                tracing::warn!(error = %err, "Webhook notification failed");
            }
        });
    }

    // 4. Email (SMTP)
    if prefs.email.enabled {
        let cfg = prefs.email.clone();
        let t = title.to_string();
        let m = message.to_string();
        std::thread::spawn(move || {
            if let Err(err) = send_email(&cfg, &t, &m) {
                tracing::warn!(error = %err, "SMTP email notification failed");
            }
        });
    }
}

pub fn test_provider(prefs: &AppPreferences, provider: &str) -> Result<(), String> {
    let title = "Synvero Test Notification";
    let body = "Your Synvero notification channel is configured and working.";
    match provider {
        "ntfy" => {
            if prefs.ntfy.topic.trim().is_empty() {
                return Err("ntfy topic is empty".into());
            }
            let mut cfg = prefs.ntfy.clone();
            cfg.enabled = true;
            cfg.notify_on_success = true;
            send_ntfy_async(&cfg, title, body, false);
            Ok(())
        }
        "gotify" => send_gotify(&prefs.gotify, title, body),
        "webhook" => send_webhook(&prefs.webhook, title, body, false),
        "email" => send_email(&prefs.email, title, body),
        other => Err(format!("Unknown notification provider: {other}")),
    }
}

fn send_gotify(cfg: &GotifyConfig, title: &str, message: &str) -> Result<(), String> {
    let server = cfg.server_url.trim().trim_end_matches('/');
    if server.is_empty() {
        return Err("Gotify server URL is empty".into());
    }
    let token = synvero_state::get_secret(SECRET_GOTIFY_TOKEN)
        .ok_or_else(|| "Gotify app token is not configured".to_string())?;

    let url = format!("{server}/message");
    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();
    agent
        .post(&url)
        .set("X-Gotify-Key", &token)
        .send_json(json!({
            "title": title,
            "message": message,
            "priority": cfg.priority,
        }))
        .map_err(|e| format!("Gotify request failed: {e}"))?;
    Ok(())
}

fn send_webhook(
    cfg: &WebhookConfig,
    title: &str,
    message: &str,
    is_error: bool,
) -> Result<(), String> {
    let url = cfg.url.trim();
    if url.is_empty() {
        return Err("Webhook URL is empty".into());
    }
    let payload = match cfg.format {
        WebhookFormat::GenericJson => json!({
            "app": "Synvero",
            "title": title,
            "message": message,
            "severity": if is_error { "error" } else { "info" },
        }),
        WebhookFormat::Discord => json!({
            "content": format!("**{title}**\n{message}")
        }),
        WebhookFormat::Slack => json!({
            "text": format!("*{title}*\n{message}")
        }),
    };

    let agent = ureq::AgentBuilder::new()
        .timeout(Duration::from_secs(6))
        .build();
    agent
        .post(url)
        .send_json(payload)
        .map_err(|e| format!("Webhook request failed: {e}"))?;
    Ok(())
}

fn send_email(cfg: &EmailConfig, title: &str, message: &str) -> Result<(), String> {
    if cfg.smtp_host.trim().is_empty()
        || cfg.from_address.trim().is_empty()
        || cfg.to_address.trim().is_empty()
    {
        return Err("SMTP host, from address, and to address are required".into());
    }

    let email = Message::builder()
        .from(
            cfg.from_address
                .parse()
                .map_err(|e| format!("Invalid from address: {e}"))?,
        )
        .to(cfg
            .to_address
            .parse()
            .map_err(|e| format!("Invalid to address: {e}"))?)
        .subject(title)
        .header(ContentType::TEXT_PLAIN)
        .body(message.to_string())
        .map_err(|e| format!("Failed to build email: {e}"))?;

    let mut builder = if cfg.use_starttls {
        SmtpTransport::starttls_relay(cfg.smtp_host.trim())
            .map_err(|e| format!("SMTP STARTTLS error: {e}"))?
    } else {
        SmtpTransport::builder_dangerous(cfg.smtp_host.trim())
    }
    .port(cfg.smtp_port)
    .timeout(Some(Duration::from_secs(10)));

    if !cfg.username.trim().is_empty() {
        let password = synvero_state::get_secret(SECRET_SMTP_PASSWORD).unwrap_or_default();
        builder = builder.credentials(Credentials::new(cfg.username.trim().to_string(), password));
    }

    let mailer = builder.build();
    mailer
        .send(&email)
        .map_err(|e| format!("SMTP send failed: {e}"))?;
    Ok(())
}
