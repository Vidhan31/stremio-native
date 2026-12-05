//! Slint presentation of crash reporter dialogs.

use std::process::Command;

use client_core::crash_handler::CrashDialogContext;

pub fn present(ctx: &CrashDialogContext<'_>) -> bool {
    show_crash_dialog(ctx)
}

fn show_crash_dialog(ctx: &CrashDialogContext<'_>) -> bool {
    if let Ok(dialog) = crate::CrashDialog::new() {
        use slint::ComponentHandle as _;

        dialog.set_app_version(env!("CARGO_PKG_VERSION").into());
        dialog.set_build_version(env!("STREMIO_BUILD_VERSION").into());
        let log_path_str = ctx.log_dir.join("stremio.log").display().to_string();
        dialog.set_log_path(log_path_str.clone().into());

        let dump_path_str = ctx
            .dump_path
            .map(|p| p.display().to_string())
            .unwrap_or_default();
        dialog.set_dump_path(dump_path_str.clone().into());

        let error_detail = ctx
            .error
            .unwrap_or("Native exception captured into minidump.")
            .to_owned();
        dialog.set_error_message(error_detail.clone().into());

        dialog.on_open_folder({
            let dir = ctx.crash_dir.to_path_buf();
            move || {
                let _ = open::that(&dir);
            }
        });

        dialog.on_copy_report({
            let weak_dialog = dialog.as_weak();
            let metadata_str = ctx.metadata.unwrap_or_default().to_owned();
            let dump_str = dump_path_str;
            let log_str = log_path_str;
            let error_str = error_detail;
            move || {
                let report_text = format!(
                    "### Stremio Crash Report\n- **Version**: {}\n- **Build**: {}\n- **Minidump**: `{}`\n- **Log**: `{}`\n- **Capture status**: {}\n\n**Process metadata**:\n```\n{}\n```\n",
                    env!("CARGO_PKG_VERSION"),
                    env!("STREMIO_BUILD_VERSION"),
                    dump_str,
                    log_str,
                    error_str,
                    metadata_str
                );
                if let Ok(mut clipboard) = arboard::Clipboard::new() {
                    let _ = clipboard.set_text(report_text);
                }
                if let Some(d) = weak_dialog.upgrade() {
                    d.set_copied_notification(true);
                }
            }
        });

        dialog.on_report_github(|| {
            let github_url = "https://github.com/stremio-native/stremio-native/issues/new?template=bug_report.md&title=%5BCrash%5D+Application+Crash+Report";
            let _ = open::that(github_url);
        });

        dialog.on_restart_app(|| {
            if let Ok(exe) = std::env::current_exe() {
                let _ = Command::new(exe).spawn();
            }
            let _ = slint::quit_event_loop();
        });

        dialog.on_close_dialog(|| {
            let _ = slint::quit_event_loop();
        });

        if dialog.run().is_ok() {
            return true;
        }
    }

    false
}
