//! Moving backups to a new place (`krate_core::cloud::transfer`). The user
//! chooses the new destination as usual; the one backed up to before is
//! remembered, and its backups can be copied over. Deleting the old copies is
//! a second step the user asks for.

use krate_core::cloud::transfer::{self, Deleted, Report};
use krate_core::datadir;

use super::*;

/// Setting: where the backups were before the destination was changed.
const KEY_PREVIOUS: &str = "cloud_previous_destination";
pub(super) static STOP: AtomicBool = AtomicBool::new(false);

pub(super) fn previous(lib: &Library) -> CmdResult<Option<Destination>> {
    Ok(lib
        .setting(KEY_PREVIOUS)?
        .and_then(|json| serde_json::from_str(&json).ok()))
}

/// The destination is changing from `old` to `new`: remember `old` if
/// something was backed up there.
pub(super) fn destination_changed(
    lib: &mut Library,
    db: &Path,
    old: Option<&Destination>,
    new: Option<&Destination>,
) -> CmdResult<()> {
    if new.is_some() && previous(lib)?.as_ref() == new {
        lib.set_setting(KEY_PREVIOUS, "")?;
    } else if let Some(old) = old.filter(|old| Some(*old) != new)
        && state::load(db).is_some_and(|s| &s.destination == old)
    {
        lib.set_setting(KEY_PREVIOUS, &json(old)?)?;
    }
    Ok(())
}

/// The old and the new destination, both ready to use.
fn places(app: &AppHandle) -> CmdResult<(Destination, Destination)> {
    let state = app.state::<AppState>();
    let lib = locked(&state)?;
    let old = previous(&lib)?;
    let new = destination(&lib)?;
    old.zip(new)
        .ok_or_else(|| CommandError("there are no earlier backups to move".into()))
}

/// Copy the earlier backups to the chosen destination. The old place is only
/// read.
#[tauri::command]
pub async fn cloud_move(app: AppHandle) -> CmdResult<Report> {
    blocking(move || {
        let _one = busy()?;
        STOP.store(false, Ordering::Relaxed);
        let (old, new) = places(&app)?;
        let (from, to) = (open_store(&app, &old)?, open_store(&app, &new)?);
        let report = transfer::transfer(
            from.as_ref(),
            to.as_ref(),
            &data_dir(&app)?.join("cloud-temp"),
            &STOP,
            &progress_to(&app),
        )?;
        // Everything is there: what was backed up is now backed up here.
        if report.complete {
            let db = database(&app.state::<AppState>())?;
            if let Some(mut remembered) = state::load(db).filter(|s| s.destination == old) {
                remembered.destination = new;
                state::save(db, &remembered);
            }
        }
        auto::changed(&app);
        Ok(report)
    })
    .await
}

/// Is `folder` a folder that the app of `remote`'s service keeps in step?
/// Then both are the same files, and deleting one deletes the other.
fn same_files(folder: &Destination, remote: &Destination) -> bool {
    let (Destination::Folder { path }, Destination::Rclone { remote }) = (folder, remote) else {
        return false;
    };
    let service = Service::from_remote(remote).map(Service::name);
    service.is_some() && datadir::synced_service(path) == service
}

/// Delete the moved backups from the old place. The app asks first.
#[tauri::command]
pub async fn cloud_move_delete_old(app: AppHandle) -> CmdResult<Deleted> {
    blocking(move || {
        let _one = busy()?;
        STOP.store(false, Ordering::Relaxed);
        let (old, new) = places(&app)?;
        if same_files(&old, &new) || same_files(&new, &old) {
            return Err(CommandError(
                "the folder and the account may hold the very same files, so deleting the old \
                 ones could delete the new ones too. Delete by hand if you're sure they differ."
                    .into(),
            ));
        }
        let (from, to) = (open_store(&app, &old)?, open_store(&app, &new)?);
        let done = transfer::delete_old(
            from.as_ref(),
            to.as_ref(),
            &data_dir(&app)?.join("cloud-temp"),
            &STOP,
            &progress_to(&app),
        )?;
        if done.kept.is_empty() && !done.stopped {
            locked(&app.state::<AppState>())?.set_setting(KEY_PREVIOUS, "")?;
        }
        Ok(done)
    })
    .await
}

/// Leave the earlier backups where they are and stop offering to move them.
#[tauri::command]
pub fn cloud_move_forget(app: AppHandle) -> CmdResult<()> {
    let state = app.state::<AppState>();
    database(&state)?;
    locked(&state)?.set_setting(KEY_PREVIOUS, "")?;
    Ok(())
}
