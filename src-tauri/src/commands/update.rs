use tauri::AppHandle;

use crate::core::Result;
use crate::update::{self, AppUpdateStatus};
use crate::window;

#[tauri::command]
pub async fn check_for_updates(app: AppHandle) -> Result<AppUpdateStatus> {
    update::check(&app.package_info().version).await
}

#[tauri::command]
pub async fn open_update_window(app: AppHandle) -> Result<()> {
    window::show_window(&app, window::UPDATE_WINDOW_LABEL)
}
