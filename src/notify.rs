pub fn send_notification(title: &str, body: &str) {
    #[cfg(target_os = "windows")]
    {
        use notify_rust::Notification;
        let mut notif = Notification::new();
        notif
            .app_id("VampYTD")
            .appname("VampYTD")
            .summary(title)
            .body(body);

        let icon_path = crate::config::app_icon_path();
        if icon_path.exists() {
            if let Some(icon_str) = icon_path.to_str() {
                notif.icon(icon_str);
            }
        }
        let _ = notif.show();
    }
    #[cfg(not(target_os = "windows"))]
    {
        use notify_rust::Notification;
        let _ = Notification::new()
            .appname("VampYTD")
            .summary(title)
            .body(body)
            .show();
    }
}
