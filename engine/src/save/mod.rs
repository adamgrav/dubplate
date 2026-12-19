//! Save reviewed changes one file at a time. Never write into a source file.
//! Before atomic exchange we relinquish the tempfile's automatic cleanup: its
//! path will hold the original and must survive an error, a panic or a crash.
mod journal;
mod plan;
pub mod storage;
pub use journal::{Journal, Phase, Record, journals, latest_interruption};
pub use plan::{Item, Mode, Plan, Step};

use crate::{
    media::{self, Stamp},
    tag,
    tools::Cancel,
};
use anyhow::{Context, Result, ensure};
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use storage::{matches, parent, sync_dir};

#[derive(Debug)]
pub struct Report {
    pub journal: PathBuf,
    pub completed: Vec<(PathBuf, PathBuf)>,
    pub error: Option<String>,
}

fn perform(
    step: &Step,
    index: usize,
    j: &mut Journal,
    cancel: &Cancel,
    report: &mut impl FnMut(&Record),
) -> Result<()> {
    let t = &step.item.track;
    let update = j.records[index].update;
    cancel.check()?;
    t.stamp.check(&t.path)?;
    if update {
        storage::direct(t)?;
    }
    let folder = storage::folder(&step.root, &step.destination, true)?;
    storage::local(&folder, update)?;
    ensure!(
        fs::metadata(&folder)?.dev() == step.device,
        "Output volume changed"
    );
    storage::space(&folder, step.required)?;
    let mut tmp = tag::temporary(&folder, &media::extension(&t.path))?;
    let staging = &mut j.records[index];
    staging.phase = Phase::Staging;
    staging.temporary = Some(tmp.path().to_path_buf());
    staging.prepared = Some(Stamp::read(tmp.path())?);
    j.persist(index)?;
    report(&j.records[index]);
    tag::prepare_into(t, &step.item.patch, &mut tmp, cancel)?;
    if update {
        storage::preserve(t, tmp.as_file())?;
    }
    let prepared = Stamp::read(tmp.path())?;
    sync_dir(&folder)?;
    j.records[index].prepared = Some(prepared);
    j.records[index].phase = Phase::Prepared;
    j.persist(index)?;
    report(&j.records[index]);
    cancel.check()?;
    t.stamp.check(&t.path)?;
    t.stamp.check(&step.source)?;
    ensure!(
        fs::canonicalize(&folder)? == folder,
        "Target folder changed"
    );
    prepared.check(tmp.path())?;
    if step.source != step.destination || !update {
        ensure!(
            storage::missing(&step.destination)?,
            "Destination appeared after review"
        );
    }
    if update {
        storage::direct(t)?;
    }
    let (_handle, temp) = tmp.keep()?;
    if update {
        storage::exchange(&step.source, &temp)?;
        sync_dir(parent(&step.source)?)?;
        sync_dir(&folder)?;
        if !matches(&temp, t.stamp) || !matches(&step.source, prepared) {
            if matches(&step.source, prepared) {
                storage::exchange(&step.source, &temp)?;
                sync_dir(parent(&step.source)?)?;
            }
            anyhow::bail!("Source changed during exchange. Inspect the recovery entry.");
        }
        let swapped = &mut j.records[index];
        swapped.phase = Phase::Swapped;
        swapped.retained = Some(Stamp::read(&temp)?);
        if step.destination != step.source {
            j.persist(index)?;
            report(&j.records[index]);
            if let Err(error) = storage::publish(&step.source, &step.destination) {
                if matches(&step.source, prepared) && matches(&temp, t.stamp) {
                    storage::exchange(&step.source, &temp)?;
                    sync_dir(parent(&step.source)?)?;
                    let record = &mut j.records[index];
                    record.phase = Phase::Restored;
                    record.retained = Some(Stamp::read(&temp)?);
                }
                return Err(error);
            }
            sync_dir(parent(&step.source)?)?;
        }
    } else {
        storage::publish(&temp, &step.destination)?;
    }
    sync_dir(&folder)?;
    ensure!(
        matches(&step.destination, prepared),
        "Published file changed. Inspect the recovery record."
    );
    let record = &mut j.records[index];
    record.installed = Some(Stamp::read(&step.destination)?);
    record.phase = Phase::Completed;
    j.persist(index)?;
    report(&j.records[index]);
    Ok(())
}

pub fn run(
    plan: Plan,
    base: &Path,
    cancel: &Cancel,
    mut report: impl FnMut(&Record),
) -> Result<Report> {
    cancel.check()?;
    let mut j = Journal::create(base, &plan)?;
    let mut result = Report {
        journal: j.path.clone(),
        completed: vec![],
        error: None,
    };
    for (index, step) in plan.steps.iter().enumerate() {
        match perform(step, index, &mut j, cancel, &mut report)
            .with_context(|| step.item.track.title().to_string())
        {
            Ok(()) => result
                .completed
                .push((step.item.track.path.clone(), step.destination.clone())),
            Err(e) => {
                let r = &mut j.records[index];
                let msg = format!("{e:#}");
                r.message = Some(msg.clone());
                if !matches!(r.phase, Phase::Completed | Phase::Swapped | Phase::Restored) {
                    r.phase = Phase::Failed;
                }
                j.persist(index)?;
                report(&j.records[index]);
                result.error = Some(msg);
                break;
            }
        }
    }
    Ok(result)
}
