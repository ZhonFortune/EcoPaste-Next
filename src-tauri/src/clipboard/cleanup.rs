//! 历史清理后台任务：按 `clipboard.history.retention` + `maxCount` 定期裁剪。
//!
//! 启动即跑一次；之后按用户设置的清理周期触发，每次都从 `SettingsStore` 取最新配置——
//! 用户在偏好里调时长 / 上限后不必重启即可生效。置顶与收藏项一律保留（由 [`cleanup_history`] 保证）。

use std::fs;
use std::io::ErrorKind;
use std::path::{Component, Path};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use chrono::{DateTime, Duration as ChronoDuration, Utc};
use serde_json::json;
use tauri::{AppHandle, Emitter, Manager};

use super::storage::ImageStore;
use super::watcher::CLIPBOARD_UPDATED_EVENT;
use crate::core::Result;
use crate::db::items::{cleanup_history, delete_missing_file_items, file_cleanup_candidates};
use crate::db::DatabaseState;
use crate::settings::{Retention, RetentionUnit, SettingsStore};

/// 调度器检查设置与到期状态的频率；真正清理只在用户设置周期到期后执行。
const SCHEDULER_TICK_INTERVAL: Duration = Duration::from_secs(60);
const FILE_CLEANUP_BATCH_SIZE: i64 = 100;
static FILE_CLEANUP_RUNNING: AtomicBool = AtomicBool::new(false);

/// 窗口打开后异步清理，连续打开时不启动重复的磁盘探测。
pub(crate) fn cleanup_missing_files_on_open(app: &AppHandle) {
    if !missing_file_cleanup_enabled(app) || FILE_CLEANUP_RUNNING.swap(true, Ordering::AcqRel) {
        return;
    }

    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        let mut removed = 0;
        if let Err(err) = cleanup_missing_files(&app, &mut removed).await {
            log::warn!("missing file history cleanup failed: {err}");
        }
        if removed > 0 {
            log::info!("missing file history cleanup removed {removed} item(s)");
            if let Err(err) = app.emit(
                CLIPBOARD_UPDATED_EVENT,
                json!({ "missingFilesCleaned": true }),
            ) {
                log::warn!("emit missing file cleanup event failed: {err}");
            }
        }
        FILE_CLEANUP_RUNNING.store(false, Ordering::Release);
    });
}

fn missing_file_cleanup_enabled(app: &AppHandle) -> bool {
    app.try_state::<SettingsStore>().is_some_and(|store| {
        store
            .snapshot()
            .clipboard
            .history
            .cleanup_missing_files_on_open
    })
}

/// 分批探测路径，不在磁盘 I/O 期间占用数据库连接或事务。
async fn cleanup_missing_files(app: &AppHandle, removed: &mut u64) -> Result<()> {
    let pool = app.state::<DatabaseState>().pool().await;
    let mut after_id = String::new();

    while missing_file_cleanup_enabled(app) {
        let candidates = file_cleanup_candidates(&pool, &after_id, FILE_CLEANUP_BATCH_SIZE).await?;
        let Some((last_id, _)) = candidates.last() else {
            break;
        };
        after_id.clone_from(last_id);

        let missing = tauri::async_runtime::spawn_blocking(move || {
            candidates
                .into_iter()
                .filter_map(|(id, content)| all_paths_missing(&content).then_some(id))
                .collect::<Vec<_>>()
        })
        .await
        .map_err(anyhow::Error::from)?;

        if !missing_file_cleanup_enabled(app) {
            break;
        }
        *removed += delete_missing_file_items(&pool, &missing).await?;
    }

    Ok(())
}

/// 空记录、相对路径和无法确认状态的附件都不算失效。
fn all_paths_missing(content: &str) -> bool {
    let mut paths = content
        .split('\n')
        .filter(|path| !path.is_empty())
        .peekable();
    paths.peek().is_some() && paths.all(|path| path_is_missing(Path::new(path)))
}

/// 自卷根向下探测，遇到挂载点、链接或权限错误时保留记录。
fn path_is_missing(path: &Path) -> bool {
    if !path.is_absolute() || path.components().any(|part| part == Component::ParentDir) {
        return false;
    }

    let ancestors: Vec<_> = path.ancestors().filter(|part| part.has_root()).collect();
    let Some(root) = ancestors.last() else {
        return false;
    };
    if !is_local_root(path, root) {
        return false;
    }

    for part in ancestors.iter().rev() {
        match fs::symlink_metadata(part) {
            Ok(metadata) if is_local_entry(&metadata) => {}
            Err(err) if part != root && err.kind() == ErrorKind::NotFound => return true,
            _ => return false,
        }
    }
    false
}

#[cfg(target_os = "windows")]
fn is_local_root(_path: &Path, root: &Path) -> bool {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Prefix;
    use winapi::um::{fileapi::GetDriveTypeW, winbase::DRIVE_FIXED};

    let Some(Component::Prefix(prefix)) = root.components().next() else {
        return false;
    };
    if !matches!(prefix.kind(), Prefix::Disk(_) | Prefix::VerbatimDisk(_)) {
        return false;
    }
    let wide: Vec<u16> = root
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    unsafe { GetDriveTypeW(wide.as_ptr()) == DRIVE_FIXED }
}

#[cfg(target_os = "windows")]
fn is_local_entry(metadata: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    use winapi::um::winnt::{FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_REPARSE_POINT};

    metadata.file_attributes() & (FILE_ATTRIBUTE_OFFLINE | FILE_ATTRIBUTE_REPARSE_POINT) == 0
}

#[cfg(target_os = "macos")]
fn is_local_root(path: &Path, _root: &Path) -> bool {
    !["/Volumes", "/Network", "/net", "/automount"]
        .iter()
        .any(|mount_root| path.starts_with(mount_root))
}

#[cfg(target_os = "macos")]
fn is_local_entry(metadata: &fs::Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    !metadata.file_type().is_symlink()
        && ["/", "/System/Volumes/Data"].iter().any(|root| {
            fs::metadata(root).is_ok_and(|root_metadata| root_metadata.dev() == metadata.dev())
        })
}

/// 启动历史清理后台任务：启动立即清理一次，之后按设置周期到点清理。
pub fn spawn(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        run_once(&app).await;
        let mut last_cleanup_at = Instant::now();
        let mut ticker = tokio::time::interval(SCHEDULER_TICK_INTERVAL);
        ticker.tick().await;

        loop {
            ticker.tick().await;
            let Some(interval) = cleanup_interval(&app) else {
                continue;
            };

            if last_cleanup_at.elapsed() < interval {
                continue;
            }

            run_once(&app).await;
            last_cleanup_at = Instant::now();
        }
    });
}

async fn run_once(app: &AppHandle) {
    let history = match app.try_state::<SettingsStore>() {
        Some(store) => store.snapshot().clipboard.history,
        None => return,
    };

    let cutoff = retention_cutoff(&history.retention, Utc::now());
    let max = (history.max_count > 0).then_some(history.max_count);

    if cutoff.is_none() && max.is_none() {
        return;
    }

    let pool = app.state::<crate::db::DatabaseState>().pool().await;
    match cleanup_history(&pool, cutoff, max).await {
        Ok(outcome) if outcome.removed == 0 => {}
        Ok(outcome) => {
            remove_images(app, &outcome.image_files);
            log::info!("history cleanup removed {} item(s)", outcome.removed);
            if let Err(err) = app.emit(
                CLIPBOARD_UPDATED_EVENT,
                json!({ "cleanup": outcome.removed }),
            ) {
                log::warn!("emit cleanup event failed: {err}");
            }
        }
        Err(err) => log::warn!("history cleanup failed: {err}"),
    }
}

/// 读取当前清理周期。`0` 表示关闭周期性清理。
fn cleanup_interval(app: &AppHandle) -> Option<Duration> {
    let store = app.try_state::<SettingsStore>()?;
    let hours = store.snapshot().clipboard.history.cleanup_interval_hours;

    if hours == 0 {
        return None;
    }

    Some(Duration::from_secs(u64::from(hours) * 60 * 60))
}

/// 删除被清理图片记录的落盘文件（原图 + 缩略图）。`ImageStore` 未注册或单个文件删除失败
/// 都只记日志、不阻断——清理本身已成功，残留文件最坏只是占用磁盘，不影响功能。
fn remove_images(app: &AppHandle, file_names: &[String]) {
    if file_names.is_empty() {
        return;
    }
    let Some(store) = app.try_state::<ImageStore>() else {
        log::warn!(
            "image store unavailable; skip removing {} image file(s)",
            file_names.len()
        );
        return;
    };
    for file_name in file_names {
        if let Err(err) = store.remove(file_name) {
            log::warn!("remove cleaned image {file_name} failed: {err}");
        }
    }
}

/// `Retention` → 绝对截止时间。`Forever` 或 `value == 0` 表示禁用。
/// 月份近似按 30 天处理（与前端展示口径一致，不引日历库）。
fn retention_cutoff(r: &Retention, now: DateTime<Utc>) -> Option<DateTime<Utc>> {
    if r.value == 0 {
        return None;
    }
    let dur = match r.unit {
        RetentionUnit::Forever => return None,
        RetentionUnit::Hours => ChronoDuration::hours(r.value as i64),
        RetentionUnit::Days => ChronoDuration::days(r.value as i64),
        RetentionUnit::Weeks => ChronoDuration::weeks(r.value as i64),
        RetentionUnit::Months => ChronoDuration::days((r.value as i64) * 30),
    };
    Some(now - dur)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn missing_file_cleanup_keeps_existing_or_uncertain_attachments() {
        assert!(!all_paths_missing(""));
        assert!(!all_paths_missing("relative/file.txt"));

        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let missing = root.join("missing.txt");
        let existing = root.join("existing.txt");
        fs::write(&existing, "existing").unwrap();

        assert!(all_paths_missing(missing.to_str().unwrap()));
        assert!(!all_paths_missing(&format!(
            "{}\n{}",
            missing.display(),
            existing.display()
        )));
    }

    #[test]
    fn missing_file_cleanup_keeps_unavailable_volume_paths() {
        #[cfg(target_os = "windows")]
        assert!(!all_paths_missing(r"\\server\share\missing.txt"));
        #[cfg(target_os = "macos")]
        assert!(!all_paths_missing("/Volumes/unmounted/missing.txt"));
    }

    fn now() -> DateTime<Utc> {
        DateTime::from_timestamp(1_700_000_000, 0).unwrap()
    }

    #[test]
    fn retention_cutoff_returns_none_when_disabled() {
        assert!(retention_cutoff(
            &Retention {
                value: 0,
                unit: RetentionUnit::Days
            },
            now()
        )
        .is_none());
        assert!(retention_cutoff(
            &Retention {
                value: 7,
                unit: RetentionUnit::Forever
            },
            now()
        )
        .is_none());
    }

    #[test]
    fn retention_cutoff_subtracts_by_unit() {
        let n = now();
        assert_eq!(
            retention_cutoff(
                &Retention {
                    value: 2,
                    unit: RetentionUnit::Hours
                },
                n
            ),
            Some(n - ChronoDuration::hours(2))
        );
        assert_eq!(
            retention_cutoff(
                &Retention {
                    value: 3,
                    unit: RetentionUnit::Days
                },
                n
            ),
            Some(n - ChronoDuration::days(3))
        );
        assert_eq!(
            retention_cutoff(
                &Retention {
                    value: 1,
                    unit: RetentionUnit::Weeks
                },
                n
            ),
            Some(n - ChronoDuration::weeks(1))
        );
        assert_eq!(
            retention_cutoff(
                &Retention {
                    value: 1,
                    unit: RetentionUnit::Months
                },
                n
            ),
            Some(n - ChronoDuration::days(30))
        );
    }
}
