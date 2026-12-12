//! See [Telemetry in Fanta](https://fantaisa.net/docs/telemetry) for additional information.
use futures::channel::mpsc;
pub use serde_json;
use std::sync::{Mutex, OnceLock};
pub use telemetry_events::FlexibleEvent as Event;

/// Macro to create telemetry events and send them to the telemetry queue.
///
/// By convention, the name should be "Noun Verbed", e.g. "Keymap Changed"
/// or "Project Diagnostics Opened".
///
/// The properties can be any value that implements serde::Serialize.
///
/// ```
/// # let url = "https://example.com";
/// telemetry::event!("Keymap Changed", version = "1.0.0");
/// telemetry::event!("Documentation Viewed", url, source = "Extension Upsell");
/// ```
///
/// If you want to debug logging in development, export `RUST_LOG=telemetry=trace`
#[macro_export]
macro_rules! event {
    ($name:expr) => {{
        let event = $crate::Event {
            event_type: $name.to_string(),
            event_properties: std::collections::HashMap::new(),
        };
        $crate::send_event(event);
    }};
    ($name:expr, $($key:ident $(= $value:expr)?),+ $(,)?) => {{
        let event = $crate::Event {
            event_type: $name.to_string(),
            event_properties: std::collections::HashMap::from([
                $(
                    (stringify!($key).to_string(),
                        $crate::serde_json::value::to_value(&$crate::serialize_property!($key $(= $value)?))
                            .unwrap_or_else(|_| $crate::serde_json::to_value(&()).unwrap())
                    ),
                )+
            ]),
        };
        $crate::send_event(event);
    }};
}

#[macro_export]
macro_rules! serialize_property {
    ($key:ident) => {
        $key
    };
    ($key:ident = $value:expr) => {
        $value
    };
}

pub fn send_event(event: Event) {
    if let Some(queue) = TELEMETRY_QUEUE.get() {
        queue.unbounded_send(event).ok();
    }
}

pub fn init(tx: mpsc::UnboundedSender<Event>) {
    TELEMETRY_QUEUE.set(tx).ok();
}

static TELEMETRY_QUEUE: OnceLock<mpsc::UnboundedSender<Event>> = OnceLock::new();

static LAST_UPGRADE_PROMPT_SURFACE: Mutex<Option<&'static str>> = Mutex::new(None);

/// Records that the app told the person they need an account, credits or a plan.
/// `reason` and `surface` are fixed identifiers, never message text.
pub fn upgrade_prompt(reason: &'static str, surface: &'static str) {
    send_event(upgrade_prompt_event(reason, surface));
}

fn upgrade_prompt_event(reason: &'static str, surface: &'static str) -> Event {
    if let Ok(mut last_surface) = LAST_UPGRADE_PROMPT_SURFACE.lock() {
        *last_surface = Some(surface);
    }
    Event {
        event_type: "Fanta Upgrade Prompt".into(),
        event_properties: std::collections::HashMap::from([
            ("reason".into(), reason.into()),
            ("surface".into(), surface.into()),
        ]),
    }
}

/// Where this run's latest upgrade prompt appeared, so the billing action that
/// follows can name it and the two form one funnel.
pub fn last_upgrade_prompt_surface() -> Option<&'static str> {
    LAST_UPGRADE_PROMPT_SURFACE
        .lock()
        .ok()
        .and_then(|surface| *surface)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upgrade_prompt_carries_fixed_identifiers_and_names_the_surface_for_billing() {
        let event = upgrade_prompt_event("no_credits", "agent_panel");
        assert_eq!(event.event_type, "Fanta Upgrade Prompt");
        assert_eq!(event.event_properties["reason"], "no_credits");
        assert_eq!(event.event_properties["surface"], "agent_panel");
        assert_eq!(event.event_properties.len(), 2);
        assert_eq!(last_upgrade_prompt_surface(), Some("agent_panel"));
    }
}
