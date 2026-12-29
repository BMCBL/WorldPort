//! Drives the native module through its exported C ABI, the same path BMCBL
//! uses: create an instance, submit commands, read event batches.

use std::ffi::c_void;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use bmcbl_plugin_api::native::abi::{self, EventWake, NativeModuleApi};
use worldport_protocol::{
    Command, ConversionRequest, Edition, Event, EventBatch, Features, PruningPolicy, decode_batch,
    encode_command,
};

static WAKES: AtomicUsize = AtomicUsize::new(0);

unsafe extern "C" fn wake(_context: *mut c_void) {
    WAKES.fetch_add(1, Ordering::Relaxed);
}

fn api() -> &'static NativeModuleApi {
    #[cfg(windows)]
    if let Some(path)=std::env::var_os("WORLDPORT_ABI_TEST_DLL") {
        use std::os::windows::ffi::OsStrExt;
        use std::sync::OnceLock;
        #[link(name="kernel32")]
        unsafe extern "system" {
            fn LoadLibraryW(path:*const u16)->*mut c_void;
            fn GetProcAddress(module:*mut c_void,name:*const u8)->*mut c_void;
        }
        // This isolated test process intentionally retains the module for its
        // whole lifetime. The installed BMCBL plugin is never touched.
        static ENTRY:OnceLock<usize>=OnceLock::new();
        let ptr=*ENTRY.get_or_init(||{
            let path=std::fs::canonicalize(path).expect("candidate DLL exists");
            let wide:Vec<u16>=path.as_os_str().encode_wide().chain([0]).collect();
            let module=unsafe{LoadLibraryW(wide.as_ptr())};
            assert!(!module.is_null(),"LoadLibraryW failed: {}",std::io::Error::last_os_error());
            let proc=unsafe{GetProcAddress(module,b"bmcbl_native_entry\0".as_ptr())};
            assert!(!proc.is_null());
            let entry=unsafe{std::mem::transmute::<*mut c_void,extern "C" fn()->*const abi::AbiHeader>(proc)};
            entry() as usize
        });
        return unsafe{&*(ptr as *const NativeModuleApi)};
    }
    let header = worldport_native::ffi::bmcbl_native_entry();
    // The entry point returns the header at the start of the static table.
    unsafe { &*(header.cast::<NativeModuleApi>()) }
}

struct Instance {
    id: u64,
}

impl Instance {
    fn create() -> Self {
        let mut id = 0_u64;
        let wake = EventWake {
            context: std::ptr::null_mut(),
            notify: Some(wake),
        };
        let api = api();
        let status = unsafe {
            (api.create_instance.expect("create_instance"))(std::ptr::null(), 0, wake, &mut id)
        };
        assert_eq!(status, abi::OK, "create_instance status");
        assert_ne!(id, 0);
        Self { id }
    }

    fn submit(&self, request: u64, command: &Command) {
        let bytes = encode_command(command).expect("encode command");
        let api = api();
        let status = unsafe {
            (api.submit_command.expect("submit_command"))(
                self.id,
                request,
                bytes.as_ptr(),
                u32::try_from(bytes.len()).expect("command fits"),
            )
        };
        assert_eq!(status, abi::OK, "submit_command status");
    }

    fn read(&self) -> Vec<Event> {
        let mut buffer = vec![0_u8; abi::MAX_EVENT_BATCH];
        let mut written = 0_u32;
        let api = api();
        let status = unsafe {
            (api.read_events.expect("read_events"))(
                self.id,
                buffer.as_mut_ptr(),
                u32::try_from(buffer.len()).expect("capacity fits"),
                &mut written,
            )
        };
        assert_eq!(status, abi::OK, "read_events status");
        buffer.truncate(written as usize);
        if buffer.is_empty() {
            return Vec::new();
        }
        let batch: EventBatch = decode_batch(&buffer).expect("decode batch");
        batch.events.into_iter().map(|item| item.event).collect()
    }

    fn cancel(&self, request: u64) {
        let cancel = api().cancel_command.expect("cancel_command");
        // SAFETY: the instance belongs to this test and remains alive.
        assert_eq!(unsafe { cancel(self.id, request) }, abi::OK);
    }

    fn wait_for(&self, mut matches: impl FnMut(&Event) -> bool) -> Event {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            for event in self.read() {
                if matches(&event) {
                    return event;
                }
            }
            assert!(Instant::now() < deadline, "timed out waiting for an event");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        let api = api();
        let status = unsafe { (api.destroy_instance.expect("destroy_instance"))(self.id) };
        assert_eq!(status, abi::OK, "destroy_instance status");
    }
}

fn temp_dir(name: &str) -> PathBuf {
    let nonce = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_nanos();
    std::env::temp_dir().join(format!(
        "worldport-native-{name}-{}-{nonce}",
        std::process::id()
    ))
}

fn request(source: &Path, target: &Path, edition: Edition) -> ConversionRequest {
    ConversionRequest {
        source: source.display().to_string(),
        target: target.display().to_string(),
        target_edition: Some(edition),
        target_version: None,
        features: Features::default(),
        pruning: PruningPolicy::default(),
        jobs: 0,
        compression_level: 6,
        overwrite: false,
        settings: Default::default(),
    }
}

#[test]
fn abi_converts_a_fixture_world() {
    let source = temp_dir("je");
    worldport_core::fixtures::write_world(&source).expect("fixture world");
    let target = temp_dir("be");

    let instance = Instance::create();

    // A second instance would own the same process-wide worker slot.
    let mut second = 0_u64;
    let status = unsafe {
        (api().create_instance.expect("create_instance"))(
            std::ptr::null(),
            0,
            EventWake {
                context: std::ptr::null_mut(),
                notify: Some(wake),
            },
            &mut second,
        )
    };
    assert_eq!(status, abi::BUSY, "only one instance at a time");

    instance.submit(
        1,
        &Command::Detect {
            path: source.display().to_string(),
        },
    );
    let detected = instance.wait_for(|event| matches!(event, Event::Detected { .. }));
    let Event::Detected { info, path } = detected else {
        unreachable!()
    };
    assert_eq!(info.edition, "java");
    assert_eq!(path, source.display().to_string());
    // Detect is metadata-only. Verify the region independently, then check
    // the actual converted chunk count in the completion report below.
    assert_eq!(info.level_name, "WorldPort Fixture");
    assert_eq!(info.version, "26.2");
    assert!(info.dimensions.is_empty());
    let world = worldport_core::je::JavaWorld::open(&source).expect("open fixture");
    let chunks = world
        .chunk_positions(worldport_core::je::JeDimension::Overworld)
        .expect("enumerate fixture chunks");
    assert!(!chunks.is_empty(), "fixture has a chunk");

    instance.submit(
        2,
        &Command::Start {
            request: request(&source, &target, Edition::Bedrock),
        },
    );
    let finished =
        instance.wait_for(|event| matches!(event, Event::Finished { .. } | Event::Failed { .. }));
    let Event::Finished { report } = finished else {
        panic!("conversion failed: {finished:?}");
    };
    assert_eq!(report.chunks, chunks.len() as u64, "report: {report:?}");
    assert!(report.blocks > 0, "report: {report:?}");
    assert_eq!(report.maps, 1);
    assert_eq!(report.target_path, target.display().to_string());

    instance.submit(3, &Command::Snapshot);
    let state = instance.wait_for(|event| matches!(event, Event::State { .. }));
    let Event::State {
        running,
        last_report,
        ..
    } = state
    else {
        unreachable!()
    };
    assert!(!running);
    assert!(last_report.is_some_and(|report| report.chunks >= 1));

    let cancelled_target = temp_dir("cancelled");
    instance.submit(
        4,
        &Command::Start {
            request: request(&target, &cancelled_target, Edition::Java),
        },
    );
    instance.cancel(4);
    let cancelled = instance.wait_for(|event| {
        matches!(
            event,
            Event::Cancelled | Event::Finished { .. } | Event::Failed { .. }
        )
    });
    assert!(matches!(cancelled, Event::Cancelled), "{cancelled:?}");

    let java_target = temp_dir("je-no-players");
    let mut no_players = request(&target, &java_target, Edition::Java);
    no_players.features.players = false;
    instance.submit(
        5,
        &Command::Start {
            request: no_players,
        },
    );
    let finished =
        instance.wait_for(|event| matches!(event, Event::Finished { .. } | Event::Failed { .. }));
    let Event::Finished { report } = finished else {
        panic!("Bedrock to Java conversion failed: {finished:?}");
    };
    assert_eq!(report.players, 0);
    let java =
        worldport_core::je::world::JavaWorld::open(&java_target).expect("converted Java world");
    assert!(java.player_files().expect("player files").is_empty());

    drop(instance);
    assert!(WAKES.load(Ordering::Relaxed) > 0, "events woke the host");
    let _ = std::fs::remove_dir_all(&source);
    let _ = std::fs::remove_dir_all(&target);
    let _ = std::fs::remove_dir_all(&java_target);
    let _ = std::fs::remove_dir_all(&cancelled_target);
}

/// The Python harness owns this fresh root and compares markers in real Java.
#[test]
#[ignore = "run via scripts/headless_roundtrip.py --native-abi"]
fn vanilla_headless_conversion() {
    let root = PathBuf::from(std::env::var_os("WORLDPORT_HEADLESS_ROOT").expect("harness root"));
    let edition = std::env::var("WORLDPORT_HEADLESS_DIRECTION").expect("direction");
    let (src, dst, to) = match edition.as_str() {
        "bedrock" => ("original", "bedrock", Edition::Bedrock),
        "java" => ("bedrock", "roundtrip", Edition::Java),
        value => panic!("invalid direction {value}"),
    };
    let output = root.join(dst);
    assert!(!output.exists());
    let mut spec = request(&root.join(src), &output, to);
    spec.jobs = 4;
    if edition == "java" {
        spec.target_version = Some(std::env::var("WORLDPORT_HEADLESS_VERSION").expect("version"));
    }
    let instance = Instance::create();
    instance.submit(1, &Command::Start { request: spec });
    let finished = instance.wait_for(|ev| matches!(ev, Event::Finished { .. } | Event::Failed { .. }));
    let Event::Finished { report } = finished else { panic!("{finished:?}") };
    assert!(report.chunks > 0 && report.blocks > 0, "{report:?}");
    println!("Native {edition}: {} chunks, {} blocks.", report.chunks, report.blocks);
}


// A separate, opt-in test: singleton process-wide ABI means it must not run
// concurrently with the ordinary fixture above.
#[test]
#[ignore="Set WORLDPORT_ABI_BENCH_SOURCE to the large entirely synthetic cancellation fixture"]
fn actual_dll_busy_cancel_cleanup_and_restart() {
    let source=PathBuf::from(std::env::var_os("WORLDPORT_ABI_BENCH_SOURCE").expect("synthetic source"));
    let root=temp_dir("actual-abi");std::fs::create_dir(&root).unwrap();
    let destination=root.join("conversion");
    let instance=Instance::create();
    let mut req=request(&source,&destination,Edition::Java);req.jobs=2;req.target_version=Some("26.4".into());
    req.features.block_entities=false;req.features.entities=false;req.features.players=false;
    req.features.maps=false;req.features.ticks=false;req.features.chunk_metadata=false;req.features.village_interests=false;
    let cmd=Command::Start{request:req};
    instance.submit(10,&cmd);
    let encoded=encode_command(&cmd).unwrap();
    let submit=api().submit_command.unwrap();
    assert_eq!(unsafe{submit(instance.id,11,encoded.as_ptr(),encoded.len() as u32)},abi::BUSY);
    instance.cancel(11); // wrong request: must not cancel the active one.
    let stage=instance.wait_for(|e|matches!(e,Event::Stage{stage,done,..} if stage=="terrain" && *done>0));
    assert!(matches!(stage,Event::Stage{..}));
    let started=Instant::now();instance.cancel(10);
    let terminal=instance.wait_for(|e|matches!(e,Event::Cancelled|Event::Finished{..}|Event::Failed{..}));
    assert!(matches!(terminal,Event::Cancelled),"{terminal:?}");
    assert!(!destination.exists(),"partial destination published");
    assert_eq!(std::fs::read_dir(&root).unwrap().count(),0);
    println!("actual ABI cancellation after terrain began: {:?}; wake calls {}",started.elapsed(),WAKES.load(Ordering::Relaxed));
    // A second run immediately after cancellation proves the busy slot is
    // released; destroying mid-run joins the outstanding worker.
    instance.submit(12,&cmd);
    instance.wait_for(|e|matches!(e,Event::Stage{stage,done,..} if stage=="terrain" && *done>0));
    let started=Instant::now();drop(instance);
    assert!(!destination.exists());
    assert_eq!(std::fs::read_dir(&root).unwrap().count(),0);
    println!("actual ABI destroy after terrain began: {:?}",started.elapsed());
    let instance=Instance::create();drop(instance);
    std::fs::remove_dir(&root).unwrap();
}


#[test]
#[ignore="Explicit synthetic fixture, target and DLL are required for the native benchmark"]
fn actual_dll_benchmark() {
    let source=PathBuf::from(std::env::var_os("WORLDPORT_ABI_BENCH_SOURCE").unwrap());
    let target=PathBuf::from(std::env::var_os("WORLDPORT_ABI_BENCH_TARGET").unwrap());
    assert!(!target.exists());
    let instance=Instance::create();
    let mut req=request(&source,&target,Edition::Java);
    req.jobs=4;
    req.target_version=Some("1.21.8".into());
    req.features.block_entities=false;req.features.entities=false;req.features.players=false;
    req.features.maps=false;req.features.ticks=false;req.features.chunk_metadata=false;req.features.village_interests=false;
    WAKES.store(0,Ordering::Relaxed);
    let start=Instant::now();
    instance.submit(9,&Command::Start{request:req});
    let event=instance.wait_for(|event|matches!(event,Event::Finished{..}|Event::Failed{..}|Event::Cancelled));
    let Event::Finished{report}=event else{panic!("{event:?}")};
    assert_eq!(report.chunks,16641);
    println!("WP_ABI_BENCH {}",serde_json::json!({"elapsed_ms":start.elapsed().as_millis(),
        "chunks":report.chunks,"blocks":report.blocks,"wake_calls":WAKES.load(Ordering::Relaxed)}));
}
