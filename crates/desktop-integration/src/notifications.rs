//! Cross-platform OS native desktop notifications with explicit fallback outcome
//! so applications can gracefully degrade to in-app `ToastOverlay` on headless or
//! restricted environments.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NotificationUrgency {
    Low,
    Normal,
    Critical,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotifyRequest {
    pub app_name: String,
    pub title: String,
    pub body: String,
    pub urgency: NotificationUrgency,
    pub timeout_ms: i32,
}

impl NotifyRequest {
    pub fn new(
        app_name: impl Into<String>,
        title: impl Into<String>,
        body: impl Into<String>,
    ) -> Self {
        Self {
            app_name: app_name.into(),
            title: title.into(),
            body: body.into(),
            urgency: NotificationUrgency::Normal,
            timeout_ms: 4_500,
        }
    }
}

/// Result of attempting OS notification delivery.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NotifyOutcome {
    DeliveredOsNative,
    FallbackRequired { reason: String },
}

pub trait NotifierBackend: Send + Sync {
    fn send(&self, request: &NotifyRequest) -> NotifyOutcome;
}

/// Real OS notification sender backed by `notify-rust`
/// (D-Bus `org.freedesktop.Notifications` on Linux, WinRT Toast on Windows).
#[derive(Default)]
pub struct DesktopNotifier;

impl DesktopNotifier {
    pub fn new() -> Self {
        Self
    }
}

impl NotifierBackend for DesktopNotifier {
    fn send(&self, request: &NotifyRequest) -> NotifyOutcome {
        let mut notif = notify_rust::Notification::new();
        notif
            .appname(&request.app_name)
            .summary(&request.title)
            .body(&request.body)
            .timeout(notify_rust::Timeout::Milliseconds(
                request.timeout_ms.max(0) as u32,
            ));

        #[cfg(all(unix, not(target_os = "macos")))]
        {
            let urgency = match request.urgency {
                NotificationUrgency::Low => notify_rust::Urgency::Low,
                NotificationUrgency::Normal => notify_rust::Urgency::Normal,
                NotificationUrgency::Critical => notify_rust::Urgency::Critical,
            };
            notif.urgency(urgency);
        }

        match notif.show() {
            Ok(_) => NotifyOutcome::DeliveredOsNative,
            Err(err) => NotifyOutcome::FallbackRequired {
                reason: err.to_string(),
            },
        }
    }
}

/// Deterministic notifier for unit/UI tests that forces in-app toast fallback.
pub struct FallbackOnlyNotifier {
    reason: String,
}

impl FallbackOnlyNotifier {
    pub fn new(reason: impl Into<String>) -> Self {
        Self {
            reason: reason.into(),
        }
    }
}

impl NotifierBackend for FallbackOnlyNotifier {
    fn send(&self, _request: &NotifyRequest) -> NotifyOutcome {
        NotifyOutcome::FallbackRequired {
            reason: self.reason.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fallback_notifier_signals_in_app_toast() {
        let notifier = FallbackOnlyNotifier::new("headless CI");
        let req = NotifyRequest::new("SlintRust", "テスト通知", "本文");
        assert_eq!(
            notifier.send(&req),
            NotifyOutcome::FallbackRequired {
                reason: "headless CI".to_string()
            }
        );
    }
}
