use std::time::Duration;

use synvero_core::NtfyConfig;

/// Sends a best-effort Homelab `ntfy` notification on a short-lived background thread
/// so an unreachable notification server never blocks sync execution.
pub fn send_ntfy_async(cfg: &NtfyConfig, title: &str, message: &str, is_error: bool) {
    if !cfg.enabled {
        return;
    }
    if is_error && !cfg.notify_on_error {
        return;
    }
    if !is_error && !cfg.notify_on_success {
        return;
    }

    let topic = cfg.topic.trim().trim_matches('/');
    let server = cfg.server_url.trim().trim_end_matches('/');
    if topic.is_empty() || server.is_empty() {
        return;
    }

    let url = format!("{server}/{topic}");
    let title = title.to_string();
    let body = message.to_string();
    let priority = if is_error { "high" } else { "default" };
    let tags = if is_error { "warning,synvero" } else { "white_check_mark,synvero" };

    std::thread::spawn(move || {
        let agent = ureq::AgentBuilder::new()
            .timeout(Duration::from_secs(5))
            .build();
        if let Err(err) = agent
            .post(&url)
            .set("Title", &title)
            .set("Priority", priority)
            .set("Tags", tags)
            .send_string(&body)
        {
            tracing::warn!(url = %url, error = %err, "Failed to send ntfy notification");
        }
    });
}
