//! OS 级剪贴板监听：把 [`clipboard_rs`] 的 watcher 接到「读取 → 去重入库 → emit」闭环。
//!
//! [`clipboard_rs`] 内部已实现 macOS（`NSPasteboard.changeCount` 轮询）/ Windows
//! （`AddClipboardFormatListener` → `WM_CLIPBOARDUPDATE`）的平台监听，这里不重复造。
//!
//! 监听运行在独立线程。Windows 消息循环仅发信号，采集线程处理最新的剪贴板内容。
//! 平台剪贴板句柄在实际读取的线程内创建，只有入库数据会被投递进异步运行时。

use std::io::{BufRead, BufReader, Cursor, Seek};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "windows")]
use std::sync::mpsc::{self, SyncSender};
use std::sync::Arc;
use std::time::{Duration, Instant};

use chrono::Utc;
use clipboard_rs::{ClipboardHandler, ClipboardWatcher, ClipboardWatcherContext};
use serde_json::json;
use sqlx::SqlitePool;
use tauri::{AppHandle, Emitter, Manager};
use tokio::sync::OnceCell;
#[cfg(target_os = "windows")]
use winapi::um::winuser::{GetClipboardOwner, GetClipboardSequenceNumber};

use super::app_store::AppIconStore;
use super::apps_registry::AppsRegistry;
use super::guard::WritebackGuard;
use super::ingest::build_item_with_settings;
use super::payload::ClipboardPayload;
use super::read::ClipboardReader;
use super::sound;
use super::source::{self, FrontmostApp};
use super::storage::ImageStore;
use crate::db::apps::upsert_app;
use crate::db::items::{upsert_item, UpsertResult};
use crate::db::models::{ClipboardApp, ClipboardItem, ClipboardKind};
use crate::settings::SettingsStore;

/// 剪贴板更新事件名。前端监听此事件后增量刷新 / 重新拉取列表。
pub const CLIPBOARD_UPDATED_EVENT: &str = "clipboard://updated";

/// macOS 轮询 `changeCount` 的间隔。上游 clipboard-rs 默认 500ms，对复制响应（尤其图片）
/// 偏慢；我们 fork 出 `new_with_interval` 后调到 120ms，跟手且 CPU 开销可忽略。
/// Windows 走事件驱动（`WM_CLIPBOARDUPDATE`），此值被忽略。
const CLIPBOARD_POLL_INTERVAL: std::time::Duration = std::time::Duration::from_millis(120);

/// Another clipboard listener can briefly hold the Windows clipboard open. Retry those read
/// failures within a bounded window before dropping the update.
const CLIPBOARD_READ_RETRY_DELAYS: [Duration; 3] = [
    Duration::from_millis(15),
    Duration::from_millis(35),
    Duration::from_millis(75),
];

/// 同一次图片复制的多个通知可能由不同的窗口发布，或携带不同的 PNG 编码。
const IMAGE_REPEAT_WINDOW: Duration = Duration::from_secs(2);

const PIXEL_COMPARISON_MAX_BYTES: u64 = 128 * 1024 * 1024;

fn read_with_retry<T, E>(
    retry_delays: &[Duration],
    mut read: impl FnMut() -> Result<Option<T>, E>,
) -> Result<Option<T>, E> {
    let mut result = read();
    for delay in retry_delays {
        if result.is_ok() {
            return result;
        }
        std::thread::sleep(*delay);
        result = read();
    }
    result
}

/// 监听暂停开关。托盘菜单「停止监听」翻转，handler 早返回跳过整条入库链路。
/// 用 `Arc<AtomicBool>` 跨线程共享；不停 watcher 线程本身，避免反复重建平台句柄。
#[derive(Debug, Default, Clone)]
pub struct WatcherPause(Arc<AtomicBool>);

impl WatcherPause {
    pub fn is_paused(&self) -> bool {
        self.0.load(Ordering::Relaxed)
    }

    pub fn set_paused(&self, paused: bool) {
        self.0.store(paused, Ordering::Relaxed);
    }
}

/// 把同步抓到的 [`FrontmostApp`] 落 icon 字节 + 拼成可入库的 [`ClipboardApp`]。
/// icon 落盘失败不阻断（仍保留应用名），仅 warn。
///
/// `registry` 命中缓存时优先复用，省掉一次 PNG 字节 sha256/IO；
/// 缓存未命中再走 FrontmostApp.icon_png 路径，
/// 并把结果回写缓存，让首次见到的应用后续直接命中。
pub fn materialize_source(
    store: &AppIconStore,
    registry: Option<&AppsRegistry>,
    src: FrontmostApp,
) -> ClipboardApp {
    if let Some(reg) = registry {
        if let Some(cached) = reg.get(&src.id) {
            return cached;
        }
    }

    let icon_file = src
        .icon_png
        .as_deref()
        .and_then(|bytes| match store.store(bytes) {
            Ok(name) => Some(name),
            Err(err) => {
                log::warn!("app icon store failed for {}: {err}", src.id);
                None
            }
        });
    let now = Utc::now();
    let app = ClipboardApp {
        id: src.id,
        name: src.name,
        icon_file,
        platform: src.platform,
        created_at: now,
        updated_at: now,
    };
    if let Some(reg) = registry {
        reg.insert_into_cache(app.clone());
    }
    app
}

/// 去重入库 + emit「剪贴板更新」事件。监听回调与 `read_clipboard` 命令共用，
/// 保证两条路径的入库语义与事件契约一致。失败仅记日志（监听场景无人接收 Result）。
///
/// `source_app` 为 `Some` 时先 upsert apps 表再写 item，满足 FK 约束。
/// 应用 upsert 失败不阻断条目入库——清掉 source_app_id 后继续，避免单次系统调用抽风丢内容。
pub async fn persist_and_notify(
    app: &AppHandle,
    pool: &SqlitePool,
    item: &ClipboardItem,
    source_app: Option<&ClipboardApp>,
) -> crate::core::Result<UpsertResult> {
    let mut item_to_write = item.clone();
    if let Some(src) = source_app {
        match upsert_app(pool, src).await {
            Ok(()) => {}
            Err(err) => {
                log::warn!("clipboard source app upsert failed ({}): {err}", src.id);
                item_to_write.source_app_id = None;
            }
        }
    }
    let result = upsert_item(pool, &item_to_write).await?;
    sound::maybe_play_copy(app);
    if let Err(err) = app.emit(
        CLIPBOARD_UPDATED_EVENT,
        json!({
            "id": result.id,
            "kind": item_to_write.kind,
            "deduplicated": result.deduplicated,
        }),
    ) {
        log::warn!("emit {CLIPBOARD_UPDATED_EVENT} failed: {err}");
    }
    Ok(result)
}

/// 启动监听：注册 [`WritebackGuard`] / [`ImageStore`] / [`AppIconStore`] 到 Tauri `State`
/// （供写回时打标记 / 取图 / 取来源应用图标），并在独立线程上跑 OS 级监听。
/// 应在 `setup` 中、连接池就绪后调用一次。store 创建失败属致命配置错误，直接返回错误。
pub fn init(app: &AppHandle) -> crate::core::Result<()> {
    let guard = Arc::new(WritebackGuard::new());
    app.manage(guard.clone());

    let store = ImageStore::new(app)?;
    app.manage(store.clone());

    let app_icon_store = AppIconStore::new(app)?;
    app.manage(app_icon_store.clone());

    let file_icon_store = super::FileIconStore::new(app)?;
    app.manage(file_icon_store);

    let registry = AppsRegistry::new(app.clone(), app_icon_store.clone());
    app.manage(registry.clone());

    let pause = WatcherPause::default();
    app.manage(pause.clone());

    // 启动期只把已落库的应用读进缓存；运行中应用由偏好页打开/刷新时补齐。
    {
        let registry = registry.clone();
        let excluded_app_ids = app
            .try_state::<SettingsStore>()
            .map(|store| store.snapshot().clipboard.filters.excluded_app_ids)
            .unwrap_or_default();
        tauri::async_runtime::spawn(async move {
            if let Err(err) = registry.load_from_db().await {
                log::warn!("apps registry: initial DB load failed: {err}");
            }
            if let Err(err) =
                super::apps_registry::add_apps_from_ids(registry.clone(), excluded_app_ids).await
            {
                log::warn!("apps registry: initial excluded app materialization failed: {err}");
            }
        });
    }

    super::cleanup::spawn(app.clone());
    spawn_watch_thread(app.clone(), guard, store, app_icon_store, registry, pause);
    Ok(())
}

fn spawn_watch_thread(
    app: AppHandle,
    guard: Arc<WritebackGuard>,
    store: ImageStore,
    app_icon_store: AppIconStore,
    registry: AppsRegistry,
    pause: WatcherPause,
) {
    std::thread::Builder::new()
        .name("clipboard-watcher".to_owned())
        .spawn(move || {
            let mut watcher =
                match ClipboardWatcherContext::new_with_interval(CLIPBOARD_POLL_INTERVAL) {
                    Ok(watcher) => watcher,
                    Err(err) => {
                        log::error!("clipboard watcher: failed to create watcher: {err}");
                        return;
                    }
                };

            let create_handler = move || {
                let reader = ClipboardReader::new().map_err(|err| {
                    log::error!("clipboard watcher: failed to create reader: {err}");
                    err
                })?;
                Ok::<_, crate::core::AppError>(ClipboardChangeHandler {
                    reader,
                    app,
                    guard,
                    store,
                    app_icon_store,
                    registry,
                    pause,
                    previous_image: None,
                    #[cfg(target_os = "windows")]
                    last_clipboard_sequence: 0,
                })
            };

            #[cfg(target_os = "windows")]
            {
                let (notify, pending) = mpsc::sync_channel(1);
                if let Err(err) = std::thread::Builder::new()
                    .name("clipboard-capture".to_owned())
                    .spawn(move || {
                        let Ok(mut handler) = create_handler() else {
                            return;
                        };
                        while pending.recv().is_ok() {
                            handler.on_clipboard_change();
                        }
                    })
                {
                    log::error!("clipboard watcher: failed to start capture worker: {err}");
                    return;
                }
                watcher.add_handler(WindowsClipboardSignal(notify));
            }

            #[cfg(not(target_os = "windows"))]
            {
                let Ok(handler) = create_handler() else {
                    return;
                };
                watcher.add_handler(handler);
            }

            log::info!("clipboard watcher started");
            // 阻塞直至进程退出。
            watcher.start_watch();
        })
        .expect("failed to spawn clipboard watcher thread");
}

#[cfg(target_os = "windows")]
struct WindowsClipboardSignal(SyncSender<()>);

#[cfg(target_os = "windows")]
impl ClipboardHandler for WindowsClipboardSignal {
    fn on_clipboard_change(&mut self) {
        let _ = self.0.try_send(());
    }
}

struct ClipboardChangeHandler {
    reader: ClipboardReader,
    app: AppHandle,
    guard: Arc<WritebackGuard>,
    store: ImageStore,
    app_icon_store: AppIconStore,
    registry: AppsRegistry,
    pause: WatcherPause,
    previous_image: Option<RecentImageCapture>,
    #[cfg(target_os = "windows")]
    last_clipboard_sequence: u32,
}

struct RecentImageCapture {
    observed_at: Instant,
    item: ClipboardItem,
    /// 重复通知共用一次成功入库，前一次失败时允许后一次重试。
    persisted: Arc<OnceCell<()>>,
}

impl RecentImageCapture {
    /// 兼容图片与文件通知的两种先后顺序，保留最先采集的条目。
    fn matches(&self, store: &ImageStore, payload: &ClipboardPayload) -> bool {
        if self.item.kind == ClipboardKind::Image {
            return matches_captured_image(store, &self.item.content, payload);
        }

        let path = Path::new(&self.item.content);
        match payload {
            ClipboardPayload::Image(image) => {
                if let Some(pixels) = file_pixel_hash(path) {
                    return png_pixel_hash(Cursor::new(&image.bytes)) == Some(pixels);
                }
                false
            }
            ClipboardPayload::Files(_) | ClipboardPayload::Text(_) => false,
        }
    }
}

/// 识别同一张图的剪贴板位图和单文件表示，限制对外部文件的读取范围。
fn matches_captured_image(store: &ImageStore, name: &str, payload: &ClipboardPayload) -> bool {
    let original = store.origin_path(name);
    let candidate = match payload {
        ClipboardPayload::Image(image) => {
            if format!("{}.png", blake3::hash(&image.bytes).to_hex()) == name {
                return true;
            }
            png_pixel_hash(Cursor::new(&image.bytes))
        }
        ClipboardPayload::Files(files) => {
            let [file] = files.as_slice() else {
                return false;
            };
            file_pixel_hash(Path::new(file))
        }
        ClipboardPayload::Text(_) => return false,
    };

    if let (Some(candidate), Ok(original)) = (candidate, std::fs::File::open(original)) {
        return png_pixel_hash(BufReader::new(original)) == Some(candidate);
    }
    false
}

fn image_file_format(path: &Path) -> Option<image::ImageFormat> {
    if !path.is_absolute() {
        return None;
    }

    #[cfg(target_os = "windows")]
    if !matches!(
        path.components().next(),
        Some(std::path::Component::Prefix(prefix))
            if matches!(prefix.kind(), std::path::Prefix::Disk(_) | std::path::Prefix::VerbatimDisk(_))
    ) {
        return None;
    }

    let format = image::ImageFormat::from_path(path).ok()?;
    matches!(format, image::ImageFormat::Png | image::ImageFormat::Jpeg).then_some(format)
}

/// 仅比较本地常见图片文件，格式不受支持或读取失败时继续按普通复制处理。
fn file_pixel_hash(path: &Path) -> Option<blake3::Hash> {
    let format = image_file_format(path)?;
    let metadata = path.symlink_metadata().ok()?;
    if !metadata.is_file() || metadata.len() > PIXEL_COMPARISON_MAX_BYTES {
        return None;
    }

    let file = std::fs::File::open(path).ok()?;
    pixel_hash(BufReader::new(file), format)
}

/// 使用统一的 RGBA 像素顺序比较不同编码的 PNG，并限制剪贴板图片解码的内存用量。
fn png_pixel_hash(input: impl BufRead + Seek) -> Option<blake3::Hash> {
    pixel_hash(input, image::ImageFormat::Png)
}

/// 限制解码内存，并将像素与尺寸一同纳入指纹。
fn pixel_hash(input: impl BufRead + Seek, format: image::ImageFormat) -> Option<blake3::Hash> {
    let mut reader = image::ImageReader::with_format(input, format);
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(PIXEL_COMPARISON_MAX_BYTES);
    reader.limits(limits);
    let pixels = reader.decode().ok()?.into_rgba8();

    let mut hasher = blake3::Hasher::new();
    hasher.update(&pixels.width().to_le_bytes());
    hasher.update(&pixels.height().to_le_bytes());
    hasher.update(pixels.as_raw());
    Some(hasher.finalize())
}

impl ClipboardHandler for ClipboardChangeHandler {
    fn on_clipboard_change(&mut self) {
        // 用户从托盘关掉「监听」时直接早退，不读取、不入库、不 emit。
        if self.pause.is_paused() {
            self.previous_image = None;
            #[cfg(target_os = "windows")]
            {
                self.last_clipboard_sequence = 0;
            }
            return;
        }

        let observed_at = Instant::now();
        #[cfg(target_os = "windows")]
        let sequence = unsafe { GetClipboardSequenceNumber() };
        #[cfg(target_os = "windows")]
        if sequence != 0 && sequence == self.last_clipboard_sequence {
            return;
        }
        #[cfg(target_os = "windows")]
        let clipboard_owner = unsafe { GetClipboardOwner() };

        // **先**抓前台应用：等异步入库再问，前台早就切回我们自己了。
        // 自身写回的事件会在下方 guard 处被丢弃，但 detect 仍会无害地返回我们自己的 bundle id——
        // 顺序换不得：guard 判定依赖 content_hash，必须先把 payload 读出来才能判，
        // 而 read_all 期间用户可能已经切走前台。
        let source = source::detect_frontmost();

        // 用户在偏好里勾选了「过滤此应用」时，本次复制整条直接丢弃——不读取、不入库、不 emit。
        // 提前到读 payload 前判定，省掉无效的 OS 调用 + 图片解码开销。
        if let Some(src) = &source {
            let excluded = self
                .app
                .try_state::<SettingsStore>()
                .map(|s| {
                    s.snapshot()
                        .clipboard
                        .filters
                        .excluded_app_ids
                        .iter()
                        .any(|id| id == &src.id)
                })
                .unwrap_or(false);
            if excluded {
                self.previous_image = None;
                return;
            }
        }

        let settings = self
            .app
            .try_state::<SettingsStore>()
            .map(|s| s.snapshot())
            .unwrap_or_default();

        // 同步读取 + 转换（含图片落盘）：拿到 content_hash 才能判定是否为自身写回。
        let payload = match read_with_retry(&CLIPBOARD_READ_RETRY_DELAYS, || {
            self.reader.read_with_capture(&settings.clipboard.capture)
        }) {
            Ok(Some(payload)) => payload,
            Ok(None) => return,
            Err(err) => {
                log::warn!("clipboard watcher: read failed: {err}");
                return;
            }
        };

        #[cfg(target_os = "windows")]
        let sequence_after_read = unsafe { GetClipboardSequenceNumber() };
        #[cfg(target_os = "windows")]
        if sequence != sequence_after_read && clipboard_owner != unsafe { GetClipboardOwner() } {
            return;
        }
        #[cfg(target_os = "windows")]
        let sequence_matches_snapshot = sequence != 0 && sequence == sequence_after_read;

        #[cfg(target_os = "windows")]
        if sequence_matches_snapshot {
            self.last_clipboard_sequence = sequence;
        }

        if let ClipboardPayload::Image(image) = &payload {
            if settings
                .clipboard
                .capture
                .max_image_bytes()
                .is_some_and(|limit| image.bytes.len() as u64 > limit)
            {
                self.previous_image = None;
                return;
            }
        }

        if !matches!(&payload, ClipboardPayload::Text(_))
            && self
                .guard
                .recent_image()
                .is_some_and(|name| matches_captured_image(&self.store, &name, &payload))
        {
            return;
        }

        let duplicate = self.previous_image.take().filter(|previous| {
            observed_at.duration_since(previous.observed_at) <= IMAGE_REPEAT_WINDOW
                && previous.matches(&self.store, &payload)
        });

        let build = || {
            build_item_with_settings(
                &self.store,
                &payload,
                &settings.clipboard.capture,
                &settings.clipboard.sensitive,
                settings.clipboard.content.copy_plain,
            )
        };
        let item_result = match &duplicate {
            Some(previous) => {
                if previous.persisted.initialized() {
                    self.previous_image = duplicate;
                    return;
                }
                Ok(Some(previous.item.clone()))
            }
            None => build(),
        };

        let mut item = match item_result {
            Ok(Some(item)) => item,
            Ok(None) => return,
            Err(err) => {
                log::warn!("clipboard watcher: build item failed: {err}");
                return;
            }
        };

        if duplicate.is_none() && self.guard.should_skip(&item.content_hash) {
            return;
        }

        let is_image_capture = match &payload {
            ClipboardPayload::Image(_) => true,
            ClipboardPayload::Files(files) => {
                matches!(files.as_slice(), [file] if image_file_format(Path::new(file)).is_some())
            }
            ClipboardPayload::Text(_) => false,
        };
        let image_persistence = if is_image_capture {
            let recent = duplicate.unwrap_or_else(|| RecentImageCapture {
                observed_at: Instant::now(),
                item: item.clone(),
                persisted: Arc::new(OnceCell::new()),
            });
            let persisted = Arc::clone(&recent.persisted);
            self.previous_image = Some(recent);
            Some(persisted)
        } else {
            None
        };

        let source_app =
            source.map(|src| materialize_source(&self.app_icon_store, Some(&self.registry), src));
        if let Some(src) = &source_app {
            item.source_app_id = Some(src.id.clone());
        }

        // 入库与 emit 交给异步运行时；只移动 Send 数据，不碰平台句柄。
        let app = self.app.clone();
        tauri::async_runtime::spawn(async move {
            let persist = || async {
                let pool = app.state::<crate::db::DatabaseState>().pool().await;
                persist_and_notify(&app, &pool, &item, source_app.as_ref())
                    .await
                    .map(|_| ())
            };

            let result = match image_persistence {
                Some(persisted) => persisted.get_or_try_init(persist).await.map(|_| ()),
                None => persist().await,
            };

            if let Err(err) = result {
                log::error!("clipboard watcher: persist failed: {err}");
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use clipboard_rs::{Clipboard, ClipboardContext};

    use super::*;
    use crate::clipboard::{build_item, ImageStore, WritebackGuard};
    use crate::db::items::find_item_by_id;
    use crate::db::test_support::memory_pool;

    const ZERO_DELAY_RETRIES: [Duration; 3] = [Duration::ZERO; 3];

    #[test]
    fn different_png_encodings_have_the_same_pixel_hash() {
        let rgb = image::RgbImage::from_pixel(2, 2, image::Rgb([20, 40, 60]));
        let rgba = image::RgbaImage::from_pixel(2, 2, image::Rgba([20, 40, 60, 255]));
        let mut rgb_png = Cursor::new(Vec::new());
        let mut rgba_png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(rgb)
            .write_to(&mut rgb_png, image::ImageFormat::Png)
            .unwrap();
        image::DynamicImage::ImageRgba8(rgba)
            .write_to(&mut rgba_png, image::ImageFormat::Png)
            .unwrap();

        assert_ne!(rgb_png.get_ref(), rgba_png.get_ref());
        let rgb_hash = png_pixel_hash(Cursor::new(rgb_png.into_inner())).unwrap();
        let rgba_hash = png_pixel_hash(Cursor::new(rgba_png.into_inner())).unwrap();
        assert_eq!(rgb_hash, rgba_hash);

        let different = image::RgbImage::from_pixel(2, 2, image::Rgb([20, 41, 60]));
        let mut different_png = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(different)
            .write_to(&mut different_png, image::ImageFormat::Png)
            .unwrap();
        assert_ne!(
            png_pixel_hash(Cursor::new(different_png.into_inner())),
            Some(rgb_hash),
        );
        assert!(png_pixel_hash(Cursor::new(b"invalid PNG")).is_none());
    }

    #[test]
    fn single_image_file_matches_the_captured_image_in_both_orders() {
        fn encode(image: image::DynamicImage) -> Vec<u8> {
            let mut png = Cursor::new(Vec::new());
            image.write_to(&mut png, image::ImageFormat::Png).unwrap();
            png.into_inner()
        }

        let (directory, store) = temp_image_store();
        let payload = ClipboardPayload::Image(super::super::payload::ImagePayload {
            bytes: encode(image::DynamicImage::ImageRgb8(image::RgbImage::from_pixel(
                2,
                2,
                image::Rgb([20, 40, 60]),
            ))),
            width: 2,
            height: 2,
        });
        let image = build_item(&store, &payload).unwrap().unwrap();
        let path = directory.path().join("external-image.png");
        let files = ClipboardPayload::Files(vec![path.to_str().unwrap().to_owned()]);
        let file_capture = RecentImageCapture {
            observed_at: Instant::now(),
            item: build_item(&store, &files).unwrap().unwrap(),
            persisted: Arc::new(OnceCell::new()),
        };

        for (green, matches) in [(40, true), (41, false)] {
            let bytes = encode(image::DynamicImage::ImageRgba8(
                image::RgbaImage::from_pixel(2, 2, image::Rgba([20, green, 60, 255])),
            ));
            std::fs::write(&path, bytes).unwrap();
            assert_eq!(
                matches_captured_image(&store, &image.content, &files),
                matches
            );
            assert_eq!(file_capture.matches(&store, &payload), matches);
        }
    }

    #[test]
    fn clipboard_read_retry_returns_immediate_success() {
        let attempts = Cell::new(0);

        let result = read_with_retry(&ZERO_DELAY_RETRIES, || {
            attempts.set(attempts.get() + 1);
            Ok::<_, &'static str>(Some("captured"))
        });

        assert_eq!(result, Ok(Some("captured")));
        assert_eq!(attempts.get(), 1);
    }

    #[test]
    fn clipboard_read_retry_recovers_after_transient_error() {
        let attempts = Cell::new(0);

        let result = read_with_retry(&ZERO_DELAY_RETRIES, || {
            attempts.set(attempts.get() + 1);
            if attempts.get() == 1 {
                Err("clipboard busy")
            } else {
                Ok(Some("captured"))
            }
        });

        assert_eq!(result, Ok(Some("captured")));
        assert_eq!(attempts.get(), 2);
    }

    #[test]
    fn clipboard_read_retry_does_not_retry_empty_content() {
        let attempts = Cell::new(0);

        let result = read_with_retry(&ZERO_DELAY_RETRIES, || {
            attempts.set(attempts.get() + 1);
            Ok::<Option<&'static str>, &'static str>(None)
        });

        assert_eq!(result, Ok(None));
        assert_eq!(attempts.get(), 1);
    }

    #[test]
    fn clipboard_read_retry_returns_final_error_after_exhaustion() {
        let attempts = Cell::new(0);

        let result = read_with_retry(&ZERO_DELAY_RETRIES, || {
            attempts.set(attempts.get() + 1);
            Err::<Option<&'static str>, _>(attempts.get())
        });

        assert_eq!(result, Err(4));
        assert_eq!(attempts.get(), 4);
    }

    fn temp_image_store() -> (TempDir, ImageStore) {
        let dir = TempDir::new();
        let store = ImageStore::for_test(dir.path().join("resources").join("clipboard-images"));
        (dir, store)
    }

    // 复刻 on_clipboard_change 的同步部分（读取 → 转换 → 去重判定）+ async 入库，
    // 但绕开 Tauri AppHandle / emit（无法在单测里构造），验证整条数据链路。
    // 触碰真实系统剪贴板，默认 ignore；本机用 `cargo test -- --ignored` 验证。
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "touches the real system clipboard; run with --ignored on a desktop session"]
    async fn end_to_end_text_ingests_once_then_dedups() {
        let pool = memory_pool().await;
        let guard = WritebackGuard::new();
        let (_dir, store) = temp_image_store();

        // 串行锁只覆盖触碰真实剪贴板的同步段，await DB 前即释放（不跨 await 持锁）。
        let item = {
            let _serial = crate::clipboard::test_lock::serial();
            let ctx = ClipboardContext::new().unwrap();
            ctx.set_text("e2e ecopaste watcher".to_owned()).unwrap();

            let reader = ClipboardReader::new().unwrap();
            let payload = reader
                .read_with_capture(&crate::settings::Capture::default())
                .unwrap()
                .expect("should read text");
            build_item(&store, &payload)
                .unwrap()
                .expect("should map to item")
        };
        assert!(!guard.should_skip(&item.content_hash));

        // 首次入库：新行。
        let first = upsert_item(&pool, &item).await.unwrap();
        assert!(!first.deduplicated);
        assert_eq!(
            find_item_by_id(&pool, &first.id)
                .await
                .unwrap()
                .unwrap()
                .content,
            "e2e ecopaste watcher"
        );

        // 同内容再来一次：命中去重，use_count 累加，不新增行。
        let second = upsert_item(&pool, &item).await.unwrap();
        assert!(second.deduplicated);
        assert_eq!(first.id, second.id);
        assert_eq!(
            find_item_by_id(&pool, &first.id)
                .await
                .unwrap()
                .unwrap()
                .use_count,
            2
        );
    }

    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "touches the real system clipboard; run with --ignored on a desktop session"]
    async fn writeback_guard_suppresses_self_copy() {
        let (_dir, store) = temp_image_store();
        let _serial = crate::clipboard::test_lock::serial();
        let ctx = ClipboardContext::new().unwrap();
        ctx.set_text("self writeback content".to_owned()).unwrap();

        let reader = ClipboardReader::new().unwrap();
        let payload = reader
            .read_with_capture(&crate::settings::Capture::default())
            .unwrap()
            .unwrap();
        let item = build_item(&store, &payload).unwrap().unwrap();

        // 模拟写回前登记 → 监听读到同内容 → 被抑制。
        let guard = WritebackGuard::new();
        guard.suppress(item.content_hash.clone());
        assert!(guard.should_skip(&item.content_hash));
    }

    // 验证真实剪贴板图片链路：set_image（OS 原生 TIFF）→ read_with_capture 解码为 PNG →
    // build_item 落盘原图/缩略图 → upsert 入库。覆盖合成 PNG 测不到的 OS 解码段。
    #[tokio::test(flavor = "multi_thread")]
    #[ignore = "touches the real system clipboard; run with --ignored on a desktop session"]
    async fn end_to_end_image_stores_and_ingests() {
        use clipboard_rs::common::RustImage;

        let pool = memory_pool().await;
        let (_dir, store) = temp_image_store();

        let item = {
            let _serial = crate::clipboard::test_lock::serial();
            let png = {
                use std::io::Cursor;
                let buf = image::RgbaImage::from_pixel(40, 24, image::Rgba([7, 8, 9, 255]));
                let mut out = Cursor::new(Vec::new());
                image::DynamicImage::ImageRgba8(buf)
                    .write_to(&mut out, image::ImageFormat::Png)
                    .unwrap();
                out.into_inner()
            };
            let ctx = ClipboardContext::new().unwrap();
            ctx.set_image(clipboard_rs::RustImageData::from_bytes(&png).unwrap())
                .unwrap();

            let reader = ClipboardReader::new().unwrap();
            let payload = reader
                .read_with_capture(&crate::settings::Capture::default())
                .unwrap()
                .expect("should read image");
            build_item(&store, &payload)
                .unwrap()
                .expect("image should map to item")
        };

        assert_eq!(item.kind, crate::db::models::ClipboardKind::Image);
        assert!(item.content.ends_with(".png"));
        assert!(item.width.unwrap() > 0 && item.height.unwrap() > 0);
        // 复制热路径只落原图；缩略图懒生成，此刻尚未存在。
        assert!(store.origin_path(&item.content).exists());
        assert!(!store.thumbnail_path(&item.content).exists());
        // 模拟前端首次取图：按需生成缩略图。
        assert!(store.ensure_thumbnail(&item.content).unwrap().exists());

        let result = upsert_item(&pool, &item).await.unwrap();
        assert!(!result.deduplicated);
        assert_eq!(
            find_item_by_id(&pool, &result.id)
                .await
                .unwrap()
                .unwrap()
                .kind,
            crate::db::models::ClipboardKind::Image
        );
    }

    struct TempDir(std::path::PathBuf);
    impl TempDir {
        fn new() -> Self {
            let p = std::env::temp_dir().join(format!("ecopaste-watcher-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn path(&self) -> &std::path::Path {
            &self.0
        }
    }
    impl Drop for TempDir {
        fn drop(&mut self) {
            std::fs::remove_dir_all(&self.0).ok();
        }
    }
}
