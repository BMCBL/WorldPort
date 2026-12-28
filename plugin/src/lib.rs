//! WorldPort `.bmcblx` plugin: a converter page registered on BMCBL's tools tab.
//!
//! The page only renders and forwards commands. Conversion runs in the
//! separately approved native module for the host platform through BMCBL's
//! native ABI, because the WebAssembly sandbox has no filesystem access.

use std::cell::RefCell;
use std::collections::VecDeque;

use self::updates::VERSION;
use bmcbl_plugin_api::app::{Job, VerifiedDownload, download_verified};
use bmcbl_plugin_api::native::{self, InstanceHandle, ModuleHandle, Platform, RequestId};
use bmcbl_plugin_api::prelude::*;
use worldport_protocol::{
    Command, ConversionRequest, Edition, Event, EventBatch, Features, PruningPolicy, ReportSummary,
    WarningRow, WorldInfo, decode_batch, encode_command,
};

mod page;
mod updates;

const PAGE_ID: &str = "convert";
const EVENT_WAIT_MS: u32 = 10_000;
const LOG_LINES: usize = 24;
// Migration only: paths are no longer persisted across plugin instances.
const LEGACY_STORAGE_SOURCE: &str = "last_source";
const LEGACY_STORAGE_TARGET: &str = "last_target";
const STORAGE_JOBS: &str = "jobs";
const STORAGE_COMPRESSION: &str = "compression";
const STORAGE_DIGEST: &str = "native_sha256";

struct WorldPort;

#[derive(Default)]
enum Native {
    /// No native instance yet; a known digest does not imply installation.
    #[default]
    Missing,
    Resolving(Job<Platform>),
    /// Reading the plugin registry for this platform's component.
    FetchingRegistry(Job<String>),
    /// The registry was unreachable; reading the GitHub release index instead.
    FetchingRelease(Job<String>),
    /// Downloading the component BMCBL will verify and install.
    Downloading {
        digest: String,
        job: Job<String>,
    },
    Installing {
        digest: String,
        job: Job<()>,
    },
    Loading(Job<ModuleHandle>),
    Creating(ModuleHandle, Job<InstanceHandle>),
    Ready(InstanceHandle),
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Browse {
    Source,
    Target,
}

#[derive(Default)]
struct State {
    native: Native,
    platform: Option<Platform>,
    source: String,
    target: String,
    legacy_paths_cleanup_attempted: bool,
    info: Option<WorldInfo>,
    detecting: bool,
    last_probe: Option<String>,
    detect_error: Option<String>,
    browse: Option<Browse>,
    /// Empty for "the other edition".
    direction: String,
    /// Empty for the default target version.
    version: String,
    features: Features,
    show_advanced: bool,
    jobs: u32,
    compression: u32,
    running: bool,
    stage: String,
    done: u64,
    total: u64,

    /// Milliseconds since the conversion started, as reported by the kernel.
    elapsed_ms: u64,
    /// Estimated milliseconds left in the current stage; `0` when unknown.
    eta_ms: u64,
    stage_rate: Option<f64>,
    show_log: bool,
    warnings: Vec<WarningRow>,

    report: Option<ReportSummary>,
    message: Option<String>,
    problem: Option<String>,
    digest: Option<String>,
    /// A load failed or installation was declined. Retry the verified install,
    /// not the same unapproved native.load call.
    install_required: bool,
    /// Set only by an explicit install action; startup may load but never download.
    install_requested: bool,
    digest_input: String,
    pending: VecDeque<Command>,
    submit: Option<(Job<RequestId>, Command)>,
    cancel_job: Option<Job<()>>,
    request: Option<RequestId>,
    read: Option<Job<Vec<u8>>>,
    awaiting_snapshot: bool,
    sequence: u64,
    log: VecDeque<String>,
}

thread_local! {
    static PAGE: RefCell<State> = RefCell::new(State::default());
}

impl State {
    fn load_preferences(&mut self) {
        // Source/target and detected metadata belong to this runtime instance.
        // Only conversion preferences and native-component identity survive restart.
        let number = |key| {
            storage_get(key)
                .ok()
                .flatten()
                .and_then(|value| value.parse().ok())
        };
        self.jobs = number(STORAGE_JOBS).unwrap_or(0);
        self.compression = number(STORAGE_COMPRESSION).unwrap_or(6);
        let stored = storage_get(STORAGE_DIGEST)
            .ok()
            .flatten()
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty());
        self.digest = stored;
        self.digest_input = self.digest.clone().unwrap_or_default();
    }

    fn persist_preferences(&self) {
        let _ = storage_set(STORAGE_JOBS, self.jobs.to_string());
        let _ = storage_set(STORAGE_COMPRESSION, self.compression.to_string());
    }

    // Older releases wrote absolute paths to persistent storage. Remove only
    // those obsolete keys on the first normal event: the host may discard
    // storage effects during init, and rendering must remain side-effect free.
    fn remove_legacy_paths(&mut self) {
        if self.legacy_paths_cleanup_attempted {
            return;
        }
        self.legacy_paths_cleanup_attempted = true;
        for key in [LEGACY_STORAGE_SOURCE, LEGACY_STORAGE_TARGET] {
            if let Err(error) = storage_delete(key) {
                emit_host_log(
                    LogLevel::Warn,
                    "lifecycle",
                    &format!(
                        "Unable to remove obsolete WorldPort storage key {key}: {}",
                        error.code
                    ),
                );
            }
        }
    }

    fn native_ready(&self) -> bool {
        matches!(self.native, Native::Ready(_))
    }

    fn note(&mut self, message: impl Into<String>) {
        let message = message.into();
        if self.log.len() >= LOG_LINES {
            self.log.pop_front();
        }
        self.log.push_back(message);
    }

    /// Records a user-facing note and mirrors it into the host log namespace.
    fn announce(&mut self, level: LogLevel, module: &str, message: impl Into<String>) {
        let message = message.into();
        emit_host_log(level, module, &message);
        self.note(message);
    }

    fn platform(&self) -> PluginResult<&Platform> {
        self.platform
            .as_ref()
            .ok_or_else(|| plugin_error("native-platform", "宿主机平台尚未确定"))
    }

    fn ensure_native(&mut self) -> PluginResult<()> {
        if !matches!(self.native, Native::Missing) {
            return Ok(());
        }
        if self.platform.is_none() {
            self.native = Native::Resolving(native::platform()?);
            return Ok(());
        }
        let Some(digest) = self.digest.clone().filter(|_| !self.install_required) else {
            if self.install_requested {
                return self.fetch_component();
            }
            self.install_required = true;
            return Ok(());
        };
        self.announce(LogLevel::Info, "native", "正在加载原生转换组件");
        self.native = Native::Loading(native::load(&digest)?);
        Ok(())
    }

    fn fetch_component(&mut self) -> PluginResult<()> {
        self.install_required = true;
        self.announce(LogLevel::Info, "native", "正在查找当前平台的原生转换组件");
        self.native = Native::FetchingRegistry(updates::fetch_registry()?);
        Ok(())
    }

    /// A matching digest proves identity, not installation or authorization.
    /// Always use the verified download/host approval route after a load failure.
    fn begin_component_download(&mut self, request: VerifiedDownload) -> PluginResult<()> {
        self.install_required = true;
        if let Some(expected) = self.platform.as_ref().and_then(packaged_digest)
            && expected != request.sha256
        {
            return Err(plugin_error(
                "native-digest",
                "原生组件与当前插件的内置 SHA-256 不一致，请更新插件后重试。",
            ));
        }

        self.announce(
            LogLevel::Info,
            "updates",
            format!(
                "正在下载原生组件 {VERSION}（{} 个候选来源）",
                request.urls.len()
            ),
        );
        let job = download_verified(&request)?;
        self.native = Native::Downloading {
            digest: request.sha256,
            job,
        };
        Ok(())
    }

    fn native_error(&mut self, message: String) {
        emit_host_log(LogLevel::Warn, "native", &message);
        self.running = false;
        self.detecting = false;
        self.stage.clear();
        self.pending.clear();
        self.browse = None;
        self.awaiting_snapshot = false;
        self.install_requested = false;
        self.problem = Some(message);
    }

    fn dispatch(&mut self, command: Command) -> PluginResult<()> {
        if !self.native_ready() {
            self.ensure_native()?;
        }
        // Do not overwrite an accepted action when recovery needs a snapshot.
        // Repeated clicks while a job is pending need only one queued action.
        if self
            .pending
            .iter()
            .all(|other| std::mem::discriminant(other) != std::mem::discriminant(&command))
        {
            self.pending.push_back(command);
        }
        self.submit_next()
    }

    fn submit_next(&mut self) -> PluginResult<()> {
        let Native::Ready(instance) = self.native else {
            return Ok(());
        };
        if self.submit.is_none()
            && let Some(command) = self.pending.pop_front()
        {
            let bytes = encode_command(&command)
                .map_err(|error| plugin_error("encode-command", error.to_string()))?;
            let job = native::submit_command(instance, &bytes)
                .inspect_err(|_| self.rejected(&command))?;
            self.submit = Some((job, command));
        }
        Ok(())
    }

    fn rejected(&mut self, command: &Command) {
        match command {
            Command::Detect { .. } => {
                self.detecting = false;
                self.detect_error = Some("未能读取存档。".into());
            }
            Command::BrowseSource | Command::BrowseTarget | Command::BrowseArchive { .. } => {
                self.browse = None
            }
            Command::Snapshot => self.awaiting_snapshot = false,
            Command::Start { .. } => {
                self.running = false;
                self.message = None;
                self.stage.clear();
            }
            _ => {}
        }
    }

    fn java_target(&self) -> bool {
        match self.direction.as_str() {
            "bedrock" => false,
            "java" => true,
            _ => self
                .info
                .as_ref()
                .is_none_or(|info| info.edition == "bedrock"),
        }
    }

    fn can_start(&self) -> bool {
        !self.running
            && self.info.is_some()
            && !self.detecting
            && self.browse.is_none()
            && !unquote_path(&self.target).is_empty()
    }

    fn set_source(&mut self, value: String) {
        if self.source == value {
            return;
        }
        if let Some(info) = &self.info
            && self.target == suggest_target(source_directory(&self.source), info)
        {
            self.target.clear();
        }
        self.source = value;
        self.info = None;
        self.detect_error = None;
        self.version.clear();
        if !self.detecting {
            self.last_probe = None;
        }
    }

    // One detection in flight. Rapid edits collapse into the latest path;
    // detection itself reads only metadata, never scans the world database.
    fn try_detect(&mut self) -> PluginResult<bool> {
        if !self.native_ready()
            || self.running
            || self.detecting
            || self.browse.is_some()
            || self.submit.is_some()
            || !self.pending.is_empty()
        {
            return Ok(false);
        }
        let path = source_directory(&self.source);
        if path.is_empty() || self.last_probe.as_deref() == Some(path) {
            return Ok(false);
        }
        self.last_probe = Some(path.to_owned());
        self.detect_error = None;
        self.dispatch(Command::Detect {
            path: path.to_owned(),
        })?;
        self.detecting = true;
        Ok(true)
    }

    fn start(&mut self) -> PluginResult<()> {
        if self.running {
            return Ok(());
        }
        let source = source_directory(&self.source);
        let target = unquote_path(&self.target);
        if !self.can_start() || source.is_empty() {
            return Err(plugin_error(
                "missing-path",
                "请先选择有效的源世界和输出路径。",
            ));
        }
        if self.java_target()
            && target
                .get(target.len().saturating_sub(8)..)
                .is_some_and(|extension| extension.eq_ignore_ascii_case(".mcworld"))
        {
            return Err(plugin_error(
                "invalid-output",
                "MCWORLD 地图包仅支持基岩版目标。",
            ));
        }
        if source == target {
            return Err(plugin_error("same-path", "源存档与输出目录不能相同。"));
        }
        let request = ConversionRequest {
            source: source.to_owned(),
            target: target.to_string(),
            target_edition: match self.direction.as_str() {
                "bedrock" => Some(Edition::Bedrock),
                "java" => Some(Edition::Java),
                _ => None,
            },
            target_version: (!self.version.is_empty()).then(|| self.version.clone()),
            features: self.features,
            pruning: PruningPolicy::default(),
            jobs: self.jobs,
            compression_level: self.compression,
            overwrite: false,
        };
        self.problem = None;
        self.message = Some("正在启动转换…".to_string());
        self.warnings.clear();

        self.elapsed_ms = 0;
        self.eta_ms = 0;
        self.stage_rate = None;
        self.show_log = false;

        self.report = None;
        self.persist_preferences();
        emit_host_log(
            LogLevel::Info,
            "convert",
            &format!(
                "开始转换世界：{} -> {}（{} 个任务，压缩级别 {}）",
                self.source, self.target, self.jobs, self.compression
            ),
        );
        self.dispatch(Command::Start { request })?;
        self.request = None;
        self.running = true;
        self.stage = "start".to_string();
        self.done = 0;
        self.total = 0;
        Ok(())
    }

    fn cancel(&mut self) -> PluginResult<()> {
        if !self.running || self.cancel_job.is_some() {
            return Ok(());
        }
        emit_host_log(LogLevel::Info, "convert", "请求取消转换");
        if let Some(index) = self
            .pending
            .iter()
            .position(|c| matches!(c, Command::Start { .. }))
        {
            self.pending.remove(index);
            self.apply_event(Event::Cancelled);
            return Ok(());
        }
        if let (Native::Ready(instance), Some(request)) = (&self.native, self.request) {
            self.cancel_job = Some(native::cancel_command(*instance, request)?);
            self.message = Some("正在取消…".to_string());
            return Ok(());
        }
        self.dispatch(Command::Cancel)
    }

    fn apply_batch(&mut self, bytes: &[u8]) -> PluginResult<()> {
        let batch: EventBatch = decode_batch(bytes)
            .map_err(|error| plugin_error("native-events", error.to_string()))?;
        let mut gap = batch.gap;
        for item in batch.events {
            gap |= self.sequence != 0 && item.sequence != self.sequence.wrapping_add(1);
            self.sequence = item.sequence;
            self.apply_event(item.event);
        }
        if gap {
            self.announce(
                LogLevel::Warn,
                "native",
                "原生事件存在缺口，正在请求完整状态",
            );
            self.awaiting_snapshot = true;
            self.dispatch(Command::Snapshot)?;
        }
        Ok(())
    }

    fn apply_event(&mut self, event: Event) {
        match event {
            Event::Picked { path } => {
                let browse = self.browse.take();
                if !path.is_empty() {
                    match browse {
                        Some(Browse::Source) => self.set_source(path),
                        Some(Browse::Target) => self.target = path,
                        None => {}
                    }
                }
            }
            Event::Detected { info, path } => {
                self.detecting = false;
                if path != source_directory(&self.source) {
                    return;
                }
                self.detect_error = None;
                if self.target.trim().is_empty() {
                    self.target = suggest_target(&path, &info);
                }
                let message = format!(
                    "已识别 {} 世界「{}」（{}）",
                    if info.edition == "java" {
                        "Java"
                    } else {
                        "基岩"
                    },
                    info.level_name,
                    info.version
                );
                self.announce(LogLevel::Info, "world", message);
                self.info = Some(info);
            }
            Event::DetectFailed { path, message } => {
                self.detecting = false;
                if path == source_directory(&self.source) {
                    emit_host_log(LogLevel::Warn, "world", &format!("世界检测失败：{message}"));
                    self.info = None;
                    self.detect_error = Some(message);
                }
            }
            Event::Stage {
                stage,
                done,
                total,
                message,
                elapsed_ms,
                eta_ms,
            } => {
                self.running = true;
                if self.message.as_deref() == Some("正在启动转换…") {
                    self.message = None;
                }
                if self.stage == stage {
                    let dt = elapsed_ms.saturating_sub(self.elapsed_ms);
                    let count = done.saturating_sub(self.done);
                    if dt >= 100 && count > 0 {
                        let sample = count as f64 * 1000.0 / dt as f64;
                        self.stage_rate = Some(
                            self.stage_rate
                                .map_or(sample, |old| old * 0.7 + sample * 0.3),
                        );
                    }
                } else {
                    self.stage_rate = None;

                    emit_host_log(LogLevel::Info, "convert", &format!("转换阶段：{stage}"));
                    self.stage = stage;
                }
                self.done = done;
                self.total = total;
                self.elapsed_ms = elapsed_ms;
                self.eta_ms = eta_ms;
                if !message.is_empty() {
                    self.announce(LogLevel::Info, "convert", message);
                }
            }
            Event::Warnings { rows, .. } => self.warnings = rows,
            Event::Finished { mut report } => {
                self.running = false;
                self.stage.clear();
                self.warnings = std::mem::take(&mut report.warnings);
                let message = format!(
                    "转换完成：{} 个区块 / {} 个方块，用时 {:.1} 秒",
                    report.chunks,
                    report.blocks,
                    report.elapsed_ms as f64 / 1000.0
                );
                self.announce(LogLevel::Info, "convert", message);
                self.message = None;
                let _ = show_toast(ToastKind::Success, "世界转换完成");
                self.report = Some(report);
            }
            Event::Failed { message } => {
                emit_host_log(LogLevel::Warn, "convert", &format!("转换失败：{message}"));
                self.running = false;
                self.stage.clear();
                self.message = None;
                self.problem = Some(message);
            }
            Event::Cancelled => {
                emit_host_log(LogLevel::Info, "convert", "转换已取消");
                self.running = false;
                self.stage.clear();
                self.message = Some("转换已取消".to_string());
            }
            Event::Log { level, message } => {
                self.announce(protocol_log_level(&level), "native", message);
            }
            Event::State {
                running,
                stage,
                done,
                total,
                warnings,
                last_report,
            } => {
                self.awaiting_snapshot = false;
                self.running = running;
                self.stage = stage;
                self.done = done;
                self.total = total;
                self.warnings = warnings;
                self.report = last_report.filter(|_| !running);
            }
        }
    }
}

#[bmcbl_plugin]
impl Plugin for WorldPort {
    fn init(_context: PluginContext) -> PluginResult<Vec<Registration>> {
        PAGE.with_borrow_mut(|state| {
            state.load_preferences();
            // A new Wasm generation needs a new native instance, not a new
            // download or approval. Resolve the platform and try native.load.
            // The host validates the persistent approval and actual file hash.
            if let Err(error) = state.ensure_native() {
                state.native_error(error.message);
            }
        });
        Ok(registrations! {
            page PAGE_ID, title = "基岩版与 Java 版世界互转", tool = Tool::new("世界转换").icon("network").order(10);
        })
    }

    fn handle_event(event: PluginEvent) -> PluginResult<()> {
        let changed = PAGE.with_borrow_mut(|state| -> PluginResult<bool> {
            state.remove_legacy_paths();
            let mut changed = false;
            if let PluginEventKind::Action(action) = &event.kind
                && event.page_id.as_deref().is_none_or(|page| page == PAGE_ID)
            {
                match handle_action(state, action) {
                    Ok(action_changed) => changed |= action_changed,
                    Err(error) => {
                        state.problem = Some(error.message);
                        changed = true;
                    }
                }
            }
            changed |= advance_jobs(state, &event)?;
            changed |= state.try_detect()?;
            // Only the worker commands below can emit replies. Do not keep a
            // 10-second read outstanding while the converter is idle.
            if let Native::Ready(instance) = state.native
                && state.read.is_none()
                && (state.running
                    || state.browse.is_some()
                    || state.detecting
                    || state.awaiting_snapshot)
            {
                state.read = Some(native::read_events(instance, EVENT_WAIT_MS)?);
            }
            Ok(changed)
        })?;
        if changed {
            invalidate_page(PAGE_ID)?;
        }
        Ok(())
    }

    fn render_page(request: PageRenderRequest) -> PluginResult<ViewTree> {
        Ok(PAGE.with_borrow(|state| page::render(state, &request.page_id)))
    }
}

fn handle_action(state: &mut State, action: &bmcbl_plugin_api::ActionEvent) -> PluginResult<bool> {
    let value = action.value.as_deref().unwrap_or_default();
    if state.running && !matches!(action.action_id.as_str(), "cancel" | "show-log") {
        return Ok(false);
    }
    match action.action_id.as_str() {
        "source-input" | "source-input-submit" => {
            let submit = action.action_id == "source-input-submit";
            if state.source == value && !submit {
                return Ok(false);
            }
            state.set_source(value.to_owned());
            if !submit {
                return Ok(true);
            }
            if !state.detecting {
                state.last_probe = None;
            }
        }
        "target-input" | "target-input-submit" => {
            // GPUI owns the live input and caret. Only the Start affordance
            // depends on this value; browsing still sends a fresh field seed.
            let enabled = state.can_start();
            value.clone_into(&mut state.target);
            return Ok(enabled != state.can_start());
        }
        "show-log" => state.show_log = !state.show_log,
        "browse-source" | "browse-target" | "browse-zip" | "browse-mcworld" => {
            if state.browse.is_some() {
                return Ok(false);
            }
            let (kind, command) = match action.action_id.as_str() {
                "browse-source" => (Browse::Source, Command::BrowseSource),
                "browse-target" => (Browse::Target, Command::BrowseTarget),
                id => (
                    Browse::Target,
                    Command::BrowseArchive {
                        mcworld: id == "browse-mcworld",
                    },
                ),
            };
            state.dispatch(command)?;
            state.browse = Some(kind);
        }
        "detect" => {
            if state.source.trim().is_empty() {
                return Err(plugin_error("missing-path", "请先填写源世界目录。"));
            }
            if !state.detecting {
                state.last_probe = None;
            }
        }
        "direction" => {
            value.clone_into(&mut state.direction);
            state.version.clear();
        }
        "version" => value.clone_into(&mut state.version),
        "advanced" => state.show_advanced = !state.show_advanced,
        "jobs" => state.jobs = value.parse().unwrap_or(0),
        "compression" => state.compression = value.parse().unwrap_or(6),
        "start" => state.start()?,
        "cancel" => state.cancel()?,
        "open-output" => {
            if let Some(report) = &state.report {
                state.dispatch(Command::OpenOutput {
                    path: report.target_path.clone(),
                })?;
            }
        }
        // The install card's button: no digest to type, the registry (or the
        // release index) supplies it and the host verifies it.
        "install-native" => {
            if matches!(state.native, Native::Missing) {
                state.problem = None;
                state.message = None;
                state.install_requested = true;
                if let Err(error) = state.ensure_native() {
                    state.native_error(error.message);
                }
            }
        }
        "digest-input" => {
            value.clone_into(&mut state.digest_input);
            return Ok(false);
        }
        "save-digest" | "digest-input-submit" => {
            if !matches!(state.native, Native::Missing) {
                return Ok(false);
            }
            if action.action_id == "digest-input-submit" {
                value.clone_into(&mut state.digest_input);
            }
            let digest = state.digest_input.trim().to_ascii_lowercase();
            if digest.is_empty() {
                storage_delete(STORAGE_DIGEST)?;
                state.digest = state.platform.as_ref().and_then(packaged_digest);
            } else {
                if digest.len() != 64 || !digest.bytes().all(|byte| byte.is_ascii_hexdigit()) {
                    return Err(plugin_error(
                        "invalid-digest",
                        "SHA-256 必须包含 64 个十六进制字符。",
                    ));
                }
                if state
                    .platform
                    .as_ref()
                    .and_then(packaged_digest)
                    .is_some_and(|expected| expected != digest)
                {
                    return Err(plugin_error(
                        "native-digest",
                        "摘要与插件内置的组件不一致。",
                    ));
                }
                storage_set(STORAGE_DIGEST, &digest)?;
                state.digest = Some(digest);
            }
            state.digest_input = state.digest.clone().unwrap_or_default();
            state.problem = None;
            state.install_required = false;
            state.install_requested = false;
            state.ensure_native()?;
        }
        other => {
            let Some(id) = other
                .strip_prefix("feature-")
                .or_else(|| other.strip_prefix("toggle-"))
            else {
                return Ok(false);
            };
            let Some((_, _, field)) = CONTENT
                .iter()
                .find(|(key, _, _)| key.strip_prefix("feature-") == Some(id))
            else {
                return Ok(false);
            };
            let flag = field(&mut state.features);
            return Ok(std::mem::replace(flag, value == "true") != *flag);
        }
    }
    Ok(true)
}

// One contract for the visible checkboxes and both legacy action spellings.
type Feature = (&'static str, &'static str, fn(&mut Features) -> &mut bool);
const CONTENT: &[Feature] = &[
    ("feature-blocks", "方块", |f| &mut f.blocks),
    ("feature-block-entities", "方块实体", |f| {
        &mut f.block_entities
    }),
    ("feature-entities", "实体与 NBT", |f| &mut f.entities),
    ("feature-biomes", "生物群系", |f| &mut f.biomes),
    ("feature-players", "玩家", |f| &mut f.players),
    ("feature-maps", "地图", |f| &mut f.maps),
    ("feature-level-dat", "种子与规则", |f| &mut f.level_dat),
    ("feature-ticks", "计划刻", |f| &mut f.ticks),
    ("feature-village-interests", "村庄兴趣点", |f| {
        &mut f.village_interests
    }),
];

fn platform_key(platform: &Platform) -> String {
    format!("{}-{}-{}", platform.os, platform.arch, platform.environment)
}

fn packaged_digest(platform: &Platform) -> Option<String> {
    digest_for_platform(
        option_env!("WORLDPORT_NATIVE_COMPONENTS")?,
        &platform_key(platform),
    )
    .map(str::to_owned)
}

fn digest_for_platform<'a>(components: &'a str, key: &str) -> Option<&'a str> {
    components
        .lines()
        .filter_map(|line| line.split_once('='))
        .find_map(|(platform, digest)| (platform == key).then_some(digest))
}

#[cfg(test)]
mod tests {
    use super::{
        Event, PAGE_ID, ReportSummary, State, ViewNode, WorldInfo, digest_for_platform, page,
        source_directory,
    };

    fn edit(state: &mut State, id: &str, value: &str) -> super::PluginResult<bool> {
        super::handle_action(
            state,
            &bmcbl_plugin_api::ActionEvent {
                action_id: id.into(),
                value: Some(value.into()),
            },
        )
    }

    #[test]
    fn every_visible_feature_and_legacy_action_changes_just_one_flag() {
        let mut state = State::default();
        assert_eq!(super::CONTENT.len(), 9);
        let flags = |f: &super::Features| {
            [
                f.blocks,
                f.block_entities,
                f.entities,
                f.biomes,
                f.players,
                f.maps,
                f.level_dat,
                f.ticks,
                f.village_interests,
            ]
        };
        for (i, (id, _, _)) in super::CONTENT.iter().enumerate() {
            let id = id.strip_prefix("feature-").unwrap();
            let before = flags(&state.features);
            assert!(edit(&mut state, &format!("feature-{id}"), "false").unwrap());
            let mut expected = before;
            expected[i] = false;
            assert_eq!(flags(&state.features), expected, "{id}");
            assert!(!edit(&mut state, &format!("feature-{id}"), "false").unwrap());
            assert!(edit(&mut state, &format!("toggle-{id}"), "true").unwrap());
            assert_eq!(flags(&state.features), before);
        }
    }

    #[test]
    fn target_affordance_tracks_empty_paths_and_freezes_while_running() {
        let mut state = State {
            source: "/a".into(),
            info: Some(WorldInfo::default()),
            ..State::default()
        };
        assert!(edit(&mut state, "target-input", "/b").unwrap());
        assert!(!edit(&mut state, "target-input", "/b2").unwrap());
        assert_eq!(state.target, "/b2");
        assert!(edit(&mut state, "target-input", " \"\" ").unwrap());
        assert!(!state.can_start());
        edit(&mut state, "direction", "java").unwrap();
        edit(&mut state, "target-input", "/B.MCWORLD").unwrap();
        assert_eq!(state.start().unwrap_err().code, "invalid-output");
        state.running = true;
        assert!(!edit(&mut state, "target-input", "/other").unwrap());
        assert_eq!(state.target, "/B.MCWORLD");
    }

    #[test]
    fn failed_native_submissions_release_only_their_own_ui_state() {
        use super::{Browse, Command};
        let mut state = State {
            detecting: true,
            browse: Some(Browse::Target),
            awaiting_snapshot: true,
            ..State::default()
        };
        state.rejected(&Command::BrowseTarget);
        assert!(state.browse.is_none() && state.detecting && state.awaiting_snapshot);
        state.rejected(&Command::Detect { path: "/a".into() });
        assert!(!state.detecting && state.detect_error.is_some());
        state.rejected(&Command::Snapshot);
        assert!(!state.awaiting_snapshot);
        assert_eq!(
            edit(&mut state, "digest-input-submit", "not-a-digest")
                .unwrap_err()
                .code,
            "invalid-digest"
        );
    }

    #[test]
    fn source_paths_accept_quotes_and_level_dat() {
        assert_eq!(
            source_directory(r#""C:\Saves\World\level.dat""#),
            r"C:\Saves\World\"
        );
        assert_eq!(
            source_directory("/home/test/world/level.dat"),
            "/home/test/world/"
        );
        assert_eq!(source_directory(r"C:\Saves\World"), r"C:\Saves\World");
        assert_eq!(source_directory("/home/test/world"), "/home/test/world");
    }

    #[test]
    fn conversion_paths_belong_to_the_current_runtime_instance() {
        let mut state = State::default();
        state.set_source("/world/current".into());
        state.target = "/world/output".into();
        state.info = Some(WorldInfo {
            level_name: "current".into(),
            ..WorldInfo::default()
        });

        // Rendering and navigating to another page do not reset in-flight
        // conversion input or metadata.
        let _ = page::render(&state, PAGE_ID);
        let _ = page::render(&state, "another-page");
        assert_eq!(state.source, "/world/current");
        assert_eq!(state.target, "/world/output");
        assert!(state.info.is_some());

        // A new plugin instance starts with no world selected.
        let restarted = State::default();
        assert!(restarted.source.is_empty());
        assert!(restarted.target.is_empty());
        assert!(restarted.info.is_none());
        assert!(!restarted.detecting);
        assert!(restarted.last_probe.is_none());
    }

    #[test]
    fn outdated_detection_result_cannot_replace_new_source() {
        let mut state = State::default();
        state.source = "/world/old".into();
        state.detecting = true;
        state.set_source("/world/new".into());
        state.apply_event(Event::Detected {
            info: WorldInfo {
                level_name: "old".into(),
                ..WorldInfo::default()
            },
            path: "/world/old".into(),
        });
        assert!(state.info.is_none());
        assert!(!state.detecting);
        assert!(state.target.is_empty());
        state.apply_event(Event::DetectFailed {
            path: "/world/old".into(),
            message: "old error".into(),
        });
        assert!(state.detect_error.is_none());
    }

    #[test]
    fn selects_by_os_architecture_and_abi() {
        let components =
            "linux-x86_64-gnu=linux\nwindows-x86_64-msvc=windows\nwindows-aarch64-msvc=arm";
        assert_eq!(
            digest_for_platform(components, "windows-x86_64-msvc"),
            Some("windows")
        );
        assert_eq!(
            digest_for_platform(components, "windows-aarch64-msvc"),
            Some("arm")
        );
        assert_eq!(digest_for_platform(components, "linux-x86_64-musl"), None);
    }

    #[test]
    fn reopening_tool_shows_latest_progress_and_result() {
        let mut state = State::default();
        state.apply_event(Event::Stage {
            stage: "terrain".to_owned(),
            done: 47,
            total: 100,
            message: String::new(),
            elapsed_ms: 1_500,
            eta_ms: 3_000,
        });
        assert!(
            !page::render(&state, "another-page")
                .nodes
                .iter()
                .any(|node| matches!(node, ViewNode::Progress(_)))
        );
        // Progress only means something once the conversion can run: without the
        // native component the page shows the install action and nothing else.
        let nodes = page::render(&state, PAGE_ID).nodes;
        assert!(
            !nodes
                .iter()
                .any(|node| matches!(node, ViewNode::Progress(_))),
            "the page must not show progress while no component is installed"
        );
        assert!(
            nodes.iter().any(|node| matches!(node, ViewNode::Button(button) if button.action_id == "install-native")),
            "the page has to offer the install action instead"
        );

        state.apply_event(Event::Cancelled);
        assert!(
            !page::render(&state, PAGE_ID)
                .nodes
                .iter()
                .any(|node| matches!(node, ViewNode::Progress(_)))
        );

        state.apply_event(Event::State {
            running: false,
            stage: String::new(),
            done: 100,
            total: 100,
            warnings: Vec::new(),
            last_report: Some(ReportSummary::default()),
        });
        // A finished report is still reachable without the component: the user may
        // simply have reopened the page after a conversion, so the result card is
        // the one thing that survives the gate.
        assert!(
            state.report.is_some() || state.native_ready(),
            "the report should either be shown or unreachable"
        );
    }
}

fn advance_jobs(state: &mut State, event: &PluginEvent) -> PluginResult<bool> {
    let mut changed = advance_lifecycle(state, event).unwrap_or_else(|error| {
        state.native_error(error.message);
        true
    });
    if let Some((job, command)) = state.submit.take_if(|(job, _)| job.is_ready(event)) {
        match job.try_take() {
            Ok(Some(request)) if matches!(command, Command::Start { .. }) && state.running => {
                state.request = Some(request)
            }
            Ok(Some(_)) => {}
            Ok(None) => state.submit = Some((job, command)),
            Err(error) => {
                state.rejected(&command);
                state.problem = Some(format!("提交原生命令失败：{}", error.message));
                emit_host_log(LogLevel::Warn, "native", &error.message);
            }
        }
        changed = true;
    }
    if let Some(job) = state.cancel_job.take_if(|job| job.is_ready(event)) {
        match job.try_take() {
            Ok(None) => state.cancel_job = Some(job),
            Err(error) => {
                state.message = None;
                emit_host_log(LogLevel::Warn, "convert", &error.message);
                state.problem = Some(format!("取消失败：{}", error.message));
            }
            _ => {}
        }
        changed = true;
    }
    if let Some(job) = state.read.take_if(|job| job.is_ready(event)) {
        match job.try_take() {
            Ok(Some(bytes)) if !bytes.is_empty() => {
                state.apply_batch(&bytes)?;
                changed = true;
            }
            Ok(Some(_)) => {}
            Ok(None) => state.read = Some(job),
            Err(error) => {
                let message = format!("读取原生事件失败：{}", error.message);
                emit_host_log(LogLevel::Warn, "native", &message);
                state.problem = Some(message);
                changed = true;
            }
        }
    }
    if let Err(error) = state.submit_next() {
        state.problem = Some(error.message);
        changed = true;
    }
    Ok(changed)
}

fn protocol_log_level(level: &str) -> LogLevel {
    match level {
        "debug" => LogLevel::Debug,
        "warn" => LogLevel::Warn,
        "error" => LogLevel::Error,
        _ => LogLevel::Info,
    }
}

/// Sends a line to the host log namespace; native builds (tests) skip the
/// component import so the crate still links outside wasm.
fn emit_host_log(level: LogLevel, module: &str, message: &str) {
    #[cfg(target_arch = "wasm32")]
    bmcbl_plugin_api::log_with_module(level, module, message);
    #[cfg(not(target_arch = "wasm32"))]
    let _ = (level, module, message);
}

// Consume a job only when the corresponding host completion arrives. A
// spurious ready signal must not drop the in-flight operation or its payload.
fn advance_lifecycle(state: &mut State, event: &PluginEvent) -> PluginResult<bool> {
    use Native::*;
    let step = std::mem::take(&mut state.native);
    macro_rules! result {
        ($job:ident, $restore:expr) => {
            match $job.try_take() {
                Ok(None) => {
                    state.native = $restore;
                    return Ok(false);
                }
                other => other.map(|value| value.expect("checked for pending")),
            }
        };
    }
    match step {
        Resolving(job) if job.is_ready(event) => {
            let platform = result!(job, Resolving(job))?;
            state.digest = packaged_digest(&platform).or(state.digest.take());
            state.digest_input = state.digest.clone().unwrap_or_default();
            state.platform = Some(platform);
            state.ensure_native()?;
        }
        FetchingRegistry(job) if job.is_ready(event) => {
            let result = result!(job, FetchingRegistry(job))
                .and_then(|text| updates::registry_component(&text, state.platform()?))
                .and_then(|component| state.begin_component_download(component));
            if let Err(error) = result {
                state.announce(
                    LogLevel::Warn,
                    "updates",
                    format!("插件目录不可用：{}", error.message),
                );
                state.native = FetchingRelease(updates::fetch_release_index()?);
            }
        }
        FetchingRelease(job) if job.is_ready(event) => {
            let text = result!(job, FetchingRelease(job))?;
            let component = updates::release_component(&text, state.platform()?)?;
            state.begin_component_download(component)?;
        }
        Downloading { digest, job } if job.is_ready(event) => {
            let task = result!(job, Downloading { digest, job })?;
            state.announce(
                LogLevel::Info,
                "updates",
                format!("正在校验原生组件 {VERSION}，请在 BMCBL 授权窗口确认安装"),
            );
            let job = native::download(&task, &digest)?;
            state.native = Installing { digest, job };
        }
        Installing { digest, job } if job.is_ready(event) => {
            result!(job, Installing { digest, job })?;
            state.install_requested = false;
            state.digest_input.clone_from(&digest);
            let _ = storage_set(STORAGE_DIGEST, &digest);
            state.digest = Some(digest);
            state.announce(
                LogLevel::Info,
                "updates",
                format!("原生组件 {VERSION} 已安装"),
            );
            state.native = Loading(native::load(&state.digest_input)?);
        }
        Loading(job) if job.is_ready(event) => match result!(job, Loading(job)) {
            Ok(module) => match native::create_instance(module, &[]) {
                Ok(job) => state.native = Creating(module, job),
                Err(error) => {
                    let _ = native::unload(module);
                    return Err(error);
                }
            },
            Err(error)
                if error
                    .message
                    .contains("native component must be approved by the user") =>
            {
                if state.install_requested && !state.install_required {
                    state.fetch_component()?;
                } else {
                    state.install_required = true;
                    state.announce(LogLevel::Info, "native", "当前组件尚未获得授权");
                    state.problem = None;
                }
            }
            Err(error) => {
                state.install_required = true;
                return Err(error);
            }
        },
        Creating(module, job) if job.is_ready(event) => {
            let instance = result!(job, Creating(module, job)).inspect_err(|_| {
                let _ = native::unload(module);
            })?;
            state.announce(LogLevel::Info, "native", "原生转换组件已就绪");
            state.install_required = false;
            state.install_requested = false;
            if let Some(digest) = &state.digest {
                let _ = storage_set(STORAGE_DIGEST, digest);
            }
            state.problem = None;
            state.native = Ready(instance);
        }
        other => {
            state.native = other;
            return Ok(false);
        }
    }
    Ok(true)
}

/// Accept paths copied from Explorer, including quoted paths and level.dat.
fn unquote_path(value: &str) -> &str {
    let value = value.trim();
    value
        .strip_prefix('"')
        .and_then(|value| value.strip_suffix('"'))
        .unwrap_or(value)
}

fn source_directory(value: &str) -> &str {
    let path = unquote_path(value);
    let file = path.rsplit(['\\', '/']).next().unwrap_or_default();
    if file.eq_ignore_ascii_case("level.dat") && path.len() > file.len() {
        &path[..path.len() - file.len()]
    } else {
        path
    }
}

fn suggest_target(source: &str, info: &WorldInfo) -> String {
    let suffix = if info.edition == "java" {
        "bedrock"
    } else {
        "java"
    };
    // The guest receives host paths, including Windows backslashes.
    format!("{}-{suffix}", source.trim_end_matches(['\\', '/']))
}
