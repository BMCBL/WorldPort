//! Independent synthetic conversion tests, including cancellation after writers
//! made progress, a competitor creating the target, and staging cleanup.
use std::{fs,path::Path,sync::{Arc,atomic::{AtomicBool,Ordering}}};
use worldport_core::convert::{self,ConversionOptions,ConversionPlan};
use worldport_core::error::WorldPortError;

fn no_staging(parent:&Path) {
    for entry in fs::read_dir(parent).unwrap() {
        let name=entry.unwrap().file_name().to_string_lossy().into_owned();
        assert!(!name.starts_with(".worldport-"),"staging path remained: {name}");
    }
}

#[test]
fn cancellation_after_terrain_leaves_missing_or_empty_destination_untouched() {
    let root=tempfile::tempdir().unwrap();
    let source=root.path().join("source");
    worldport_core::fixtures::write_world(&source).unwrap();
    let original=fs::read(source.join("level.dat")).unwrap();
    for exists in [false,true] {
        let destination=root.path().join(format!("result-{exists}"));
        if exists {fs::create_dir(&destination).unwrap();}
        let cancel=Arc::new(AtomicBool::new(false));let signal=cancel.clone();
        // This callback happens after terrain writes, before late metadata and
        // finalization; do not just test aborting before a single byte is written.
        let options=ConversionOptions::with_cancel(cancel).with_progress(Arc::new(move|p|{
            if p.stage=="structures" {signal.store(true,Ordering::Relaxed);}
        }));
        let result=convert::run(&ConversionPlan::new(&source,&destination),&options);
        assert!(matches!(result,Err(WorldPortError::Cancelled)));
        assert_eq!(destination.exists(),exists);
        if exists {assert_eq!(fs::read_dir(&destination).unwrap().count(),0);}
        assert_eq!(fs::read(source.join("level.dat")).unwrap(),original);
        no_staging(root.path());
    }
}

#[test]
fn commit_rechecks_destination_and_does_not_replace_an_external_writer() {
    let root=tempfile::tempdir().unwrap();
    let source=root.path().join("source");worldport_core::fixtures::write_world(&source).unwrap();
    let destination=root.path().join("destination");
    let competitor=destination.clone();
    let options=ConversionOptions::default().with_progress(Arc::new(move|p|{
        if p.stage=="structures" {fs::create_dir(&competitor).unwrap();fs::write(competitor.join("keep"),b"belongs to other writer").unwrap();}
    }));
    let result=convert::run(&ConversionPlan::new(&source,&destination),&options);
    assert!(result.is_err());
    assert_eq!(fs::read(destination.join("keep")).unwrap(),b"belongs to other writer");
    assert_eq!(fs::read_dir(&destination).unwrap().count(),1);
    no_staging(root.path());
}

#[test]
fn successful_staged_publication_and_invalid_source_leave_no_staging() {
    let root=tempfile::tempdir().unwrap();let source=root.path().join("source");
    worldport_core::fixtures::write_world(&source).unwrap();
    let destination=root.path().join("result");fs::create_dir(&destination).unwrap();
    let report=convert::run(&ConversionPlan::new(&source,&destination),&ConversionOptions::default()).unwrap();
    assert_eq!(report.target_path,destination.display().to_string());
    assert!(report.counters.chunks>0 && destination.join("level.dat").exists() && destination.join("db").exists());
    no_staging(root.path());
    fs::write(source.join("level.dat"),b"invalid").unwrap();
    let corrupt_target=root.path().join("invalid");
    assert!(convert::run(&ConversionPlan::new(&source,&corrupt_target),&ConversionOptions::default()).is_err());
    assert!(!corrupt_target.exists());no_staging(root.path());
}
