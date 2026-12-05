use std::sync::Mutex;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter, Manager, State};
#[cfg(windows)]
use tauri::Url;
#[cfg(windows)]
use windows::{
    Data::Xml::Dom::XmlDocument,
    UI::Notifications::{ToastNotification, ToastNotificationManager},
    core::HSTRING,
};

#[cfg(windows)]
const ACTIVATION_URL: &str = "racktop-alert://open/server";

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct NotificationTarget {
    server_id: String,
    gpu_uuid: Option<String>,
}

#[cfg(windows)]
impl NotificationTarget {
    fn url(&self) -> Url {
        let mut url = Url::parse(ACTIVATION_URL).expect("valid notification URL");
        url.query_pairs_mut().append_pair("serverId", &self.server_id);
        if let Some(gpu_uuid) = &self.gpu_uuid {
            url.query_pairs_mut().append_pair("gpuUuid", gpu_uuid);
        }
        url
    }

    fn from_args(args: impl IntoIterator<Item = String>) -> Option<Self> {
        let mut args = args.into_iter();
        let mut url = Url::parse(&args.next()?).ok()?;
        if args.next().is_some() || url.fragment().is_some() {
            return None;
        }
        let mut server_id = None;
        let mut gpu_uuid = None;
        for (key, value) in url.query_pairs() {
            if value.is_empty() || value.len() > 256 || value.chars().any(char::is_control) {
                return None;
            }
            match key.as_ref() {
                "serverId" if server_id.is_none() => server_id = Some(value.into_owned()),
                "gpuUuid" if gpu_uuid.is_none() => gpu_uuid = Some(value.into_owned()),
                _ => return None,
            }
        }
        url.set_query(None);
        (url.as_str() == ACTIVATION_URL).then_some(Self {
            server_id: server_id?,
            gpu_uuid,
        })
    }
}

pub(crate) struct PendingActivation(Mutex<Option<NotificationTarget>>);

impl PendingActivation {
    pub(crate) fn new() -> Self {
        #[cfg(windows)]
        let target = NotificationTarget::from_args(std::env::args().skip(1));
        #[cfg(not(windows))]
        let target = None;
        Self(Mutex::new(target))
    }
}

#[cfg(windows)]
pub(crate) fn forward(app: &AppHandle, args: impl IntoIterator<Item = String>) {
    if let Some(target) = NotificationTarget::from_args(args) {
        activate(app, target);
    }
}

fn activate(app: &AppHandle, target: NotificationTarget) {
    *app.state::<PendingActivation>().0.lock().unwrap() = Some(target);
    let _ = app.emit("notification-activation", ());
    #[cfg(not(windows))]
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.show();
        let _ = window.unminimize();
        let _ = window.set_focus();
    }
}

#[tauri::command]
pub(crate) fn take_notification_activation(
    pending: State<'_, PendingActivation>,
) -> Option<NotificationTarget> {
    pending.0.lock().unwrap().take()
}

#[tauri::command]
pub(crate) async fn send_server_notification(
    app: AppHandle,
    title: String,
    body: String,
    target: NotificationTarget,
) -> Result<(), String> {
    send(app, title, body, target).await
}

#[cfg(windows)]
async fn send(
    app: AppHandle,
    title: String,
    body: String,
    target: NotificationTarget,
) -> Result<(), String> {
    show_windows_toast(&app, &title, &body, &target).map_err(|error| error.to_string())
}

#[cfg(windows)]
fn show_windows_toast(
    app: &AppHandle,
    title: &str,
    body: &str,
    target: &NotificationTarget,
) -> windows::core::Result<()> {
    let document = XmlDocument::new()?;
    document.LoadXml(&HSTRING::from(
        r#"<toast activationType="protocol"><visual><binding template="ToastGeneric"><text/><text/></binding></visual></toast>"#,
    ))?;
    document.DocumentElement()?.SetAttribute(
        &HSTRING::from("launch"),
        &HSTRING::from(target.url().as_str()),
    )?;
    let nodes = document.GetElementsByTagName(&HSTRING::from("text"))?;
    for (index, text) in [title, body].into_iter().enumerate() {
        nodes
            .Item(index as u32)?
            .AppendChild(&document.CreateTextNode(&HSTRING::from(text))?)?;
    }
    let app_id = if tauri::is_dev() {
        // The dev executable has no installed Start Menu shortcut.
        "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe"
    } else {
        app.config().identifier.as_str()
    };
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))?
        .Show(&ToastNotification::CreateToastNotification(&document)?)
}

#[cfg(target_os = "linux")]
async fn send(
    app: AppHandle,
    title: String,
    body: String,
    target: NotificationTarget,
) -> Result<(), String> {
    let handle = notify_rust::Notification::new()
        .appname("RackTop")
        .summary(&title)
        .body(&body)
        .auto_icon()
        .action("default", "打开服务器概览")
        .show_async()
        .await
        .map_err(|error| error.to_string())?;
    tauri::async_runtime::spawn(async move {
        handle
            .wait_for_action_async(|response: &notify_rust::NotificationResponse| {
                if response.is_default_action() {
                    activate(&app, target);
                }
            })
            .await;
    });
    Ok(())
}

#[cfg(target_os = "macos")]
async fn send(
    app: AppHandle,
    title: String,
    body: String,
    target: NotificationTarget,
) -> Result<(), String> {
    // The notification library waits for AppKit on a worker while Tauri pumps the main run loop.
    tauri::async_runtime::spawn_blocking(move || {
        if tauri::is_dev() {
            static DEV_SENDER: std::sync::Once = std::sync::Once::new();
            DEV_SENDER.call_once(|| {
                let _ = notify_rust::set_application("com.apple.Terminal");
            });
        }
        let response = notify_rust::Notification::new()
            .summary(&title)
            .body(&body)
            .action("open", "打开服务器概览")
            .show()
            .and_then(|handle| {
                handle.wait_for_response(|response: &notify_rust::NotificationResponse| {
                    if response.is_default_action()
                        || matches!(response, notify_rust::NotificationResponse::Action(key) if key == "open")
                    {
                        activate(&app, target.clone());
                    }
                })
            });
        if let Err(error) = response {
            eprintln!("无法发送带跳转的 macOS 通知：{error}");
        }
    });
    Ok(())
}

#[cfg(all(test, windows))]
mod tests {
    use super::*;

    #[test]
    fn parses_only_racktop_notification_targets() {
        let target = NotificationTarget {
            server_id: "server 1&2".into(),
            gpu_uuid: Some("GPU/2".into()),
        };
        assert_eq!(
            NotificationTarget::from_args([target.url().into()]),
            Some(target)
        );
        for invalid in [
            "https://open/server?serverId=s1",
            "racktop-alert://open/server?serverId=",
            "racktop-alert://open/server?serverId=s1&serverId=s2",
            "racktop-alert://open/server?serverId=s1&operation=delete",
        ] {
            assert_eq!(NotificationTarget::from_args([invalid.into()]), None);
        }
    }
}
