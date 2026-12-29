//! A directory conversion is published only after all writers completed.
//! The staging location is on the same filesystem as the destination, so no
//! second copy is necessary. A cancellation never exposes a half-written save.
use super::{ConversionOptions,ConversionPlan,Edition};
use crate::{error::{Result,WorldPortError,io_result},report::ConversionReport};
use std::{fs,io::ErrorKind,path::{Component,Path,PathBuf}};

/// Shared containment check for directories and archives, before creating
/// anything. Reject ambiguous parent-traversal and symlink final destinations.
pub(super) fn destination_parent(source:&Path,destination:&Path)->Result<PathBuf> {
    if destination.file_name().is_none() || destination.components().any(|c|matches!(c,Component::ParentDir)) {
        return Err(WorldPortError::invalid("choose an explicit output directory or file without parent traversal"));
    }
    let parent=destination.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let source=io_result(source,fs::canonicalize(source))?;
    let mut ancestor=parent;
    loop {
        match fs::symlink_metadata(ancestor) {
            Ok(_)=>break,
            Err(e) if e.kind()==ErrorKind::NotFound=>{
                ancestor=ancestor.parent().filter(|p|!p.as_os_str().is_empty()).unwrap_or(Path::new("."));
            }
            Err(e)=>return Err(WorldPortError::io(ancestor,e)),
        }
    }
    if io_result(ancestor,fs::canonicalize(ancestor))?.starts_with(&source) {
        return Err(WorldPortError::invalid("output must be outside the source world"));
    }
    io_result(parent,fs::create_dir_all(parent))?;
    let canonical=io_result(parent,fs::canonicalize(parent))?;
    if canonical.starts_with(&source) {
        return Err(WorldPortError::invalid("output must be outside the source world"));
    }
    Ok(canonical)
}

/// Return whether a safe empty ordinary output directory exists. Using
/// symlink_metadata avoids treating a dangling symlink as a missing path.
fn check_destination(path:&Path)->Result<bool> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind()==ErrorKind::NotFound=>Ok(false),
        Err(e)=> Err(WorldPortError::io(path,e)),
        Ok(meta) if meta.file_type().is_dir() && !is_link(&meta)=>
            if io_result(path,fs::read_dir(path))?.next().is_none() {Ok(true)}
            else {Err(WorldPortError::invalid("output directory is not empty; choose a new or empty directory"))},
        Ok(_)=>Err(WorldPortError::invalid("output is not an ordinary directory")),
    }
}

fn is_link(meta:&fs::Metadata)->bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        // Junctions are reparse points too, not safe empty output directories.
        meta.file_attributes() & 0x400 != 0
    }
    #[cfg(not(windows))]
    {meta.file_type().is_symlink()}
}

pub(super) fn convert(plan:&ConversionPlan, options:&ConversionOptions,source:Edition,target:Edition)->Result<ConversionReport> {
    let parent=destination_parent(&plan.source,&plan.target)?;
    let destination=parent.join(plan.target.file_name().expect("validated filename"));
    let existed=check_destination(&destination)?;
    let staging=io_result(&parent,tempfile::Builder::new().prefix(".worldport-").tempdir_in(&parent))?;
    let mut staged=plan.clone();
    staged.target=staging.path().join("world");
    staged.overwrite=false;
    let mut report=super::run_directory(&staged,options,source,target)?;
    options.check_cancelled()?;
    // Recheck just before commit. Concurrent jobs cannot overwrite a
    // completed, nonempty output. Only an empty pre-existing destination can
    // be removed, and remove_dir itself refuses nonempty directories.
    let now_exists=check_destination(&destination)?;
    if now_exists && !existed {
        return Err(WorldPortError::invalid("output was created during conversion; no existing data was overwritten"));
    }
    if existed && now_exists {io_result(&destination,fs::remove_dir(&destination))?;}
    // rename publishes the entire already-written world; there are no
    // fallible transformation steps after this point.
    if let Err(error)=fs::rename(&staged.target,&destination) {
        // Restore an explicitly chosen empty directory if publication failed.
        if existed && !destination.exists() {let _=fs::create_dir(&destination);}
        return Err(WorldPortError::io(&destination,error));
    }
    report.target_path=plan.target.display().to_string();
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn output_validation_rejects_input_descendant_without_creating_parents() {
        let root=tempfile::tempdir().unwrap();let source=root.path().join("source");
        fs::create_dir(&source).unwrap();
        assert!(destination_parent(&source,&source.join("never-created").join("world")).is_err());
        assert!(!source.join("never-created").exists());
        assert!(destination_parent(&source,&root.path().join("other").join("..").join("source").join("result")).is_err());
        assert!(!root.path().join("other").exists());
    }
    #[test]
    fn ordinary_empty_is_allowed_but_existing_content_is_not() {
        let root=tempfile::tempdir().unwrap();
        let dir=root.path().join("output");assert!(!check_destination(&dir).unwrap());
        fs::create_dir(&dir).unwrap();assert!(check_destination(&dir).unwrap());
        fs::write(dir.join("level.dat"),b"untouched").unwrap();
        assert!(check_destination(&dir).is_err());
        assert_eq!(fs::read(dir.join("level.dat")).unwrap(),b"untouched");
    }
}
